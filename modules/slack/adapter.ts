// Slack adapter — Slack-as-source. Inbound Slack messages arrive as
// `event_callback` payloads (text body plus zero-or-more file attachments).
// This adapter projects them into the unified Adapter contract so the
// translation-graph framework can run TGs over Slack messages alongside
// every other channel.
//
// Scope (R4a):
//   • Source-side introspection: a single `slack:message` entry point.
//   • Identity resolution by `record.id` (the Slack message `ts`),
//     inherited from BaseAdapter — webhook-bridged messages get back to
//     the original record via the linked_object bridge.
//   • Field reads on `external-record` positions: text / user / channel /
//     ts / thread_ts surface as scalar property reads off the cached
//     event payload.
//   • `getRelated('files', { position })`: fans a slack:message position
//     out into one slack:file position per file attachment. The retired
//     input-side `#resources` reference is gone — body + files are now
//     accessed explicitly via `Text` field + `Files` edge.
//
// Slack is BOTH source and target through ONE `slack:message` type
// (message-write-unification chunk 1). It is created only along an edge —
// post via a Channel's `Messages`, reply via a message's `Replies` — with
// the channel + thread supplied by the parent, and a `File` value riding the
// write as the message's caption. `createRecord` (below) implements it;
// `writeResource` stays undefined because Slack's outbound API doesn't model
// "attach facts + per-property evidence to an existing message".


import type {
  Adapter,
  DeleteInput,
  DeleteResult,
  DiscriminableEvent,
  EdgesFromResult,
  FileRef,
  GetFieldValueInput,
  GetRelatedInput,
  InvokeFieldFunctionInput,
  ParentLink,
  RelatedPage,
  RelatedResult,
  UpdateInput,
  UpdateResult,
  WriteInput,
  WriteResult,
} from 'movement-engine/public/adapter';
import type { Arrival, ArrivalsCapability, AwaitHead, AwaitKey } from 'engine-contracts';
import type { SchemaEntryPoint, SchemaTypeDescriptor, SourcePosition } from 'movement-engine/public/catalog';
import type { ModuleLog } from 'module-kit/define';
import type { SlackAPIClient } from './api_client';
import type { SlackWriteHost } from './write';

import { fileHandle, ownedFileSource, singleParentLink } from 'engine-contracts/adapter';
import { META_RECORD_TYPE, makeStablePosition, makeUnstablePosition, positionData, positionRecordId } from 'movement-engine/public/catalog';
import { BaseAdapter } from 'module-kit/adapter/base';
import { naturalName } from 'module-kit/adapter/name_resolution';
import { historyWindowFromWhere, type SlackHistoryWindow } from './history_window';
import {
  addReaction,
  createUnifiedMessage,
  reactionAnchorFromParent,
  replyAnchorFromParent,
  type SlackWriteAnchor,
} from './write';
import {
  SLACK_INTERACTIONS_EDGE_NAME,
  SLACK_INTERACTION_TYPE_NAME,
  SLACK_MESSAGES_EDGE_NAME,
  SLACK_MESSAGE_TIMESTAMP_ID,
  SLACK_PRESSED_AT_ID,
  SLACK_REACTIONS_EDGE_NAME,
  SLACK_REPLIES_EDGE_NAME,
  isoInstantFromSlackTs,
  slackArrivals,
  slackFileShares,
  slackMentionsApp,
  slackMessageKey,
  slackSentByThisApp,
  slackTopicOfBlocks,
  type SlackActionData,
  type SlackInteractionData,
  type SlackMessageAt,
} from './inbound';
import { SLACK_MANIFEST } from './manifest';
import { SLACK_MESSAGE_FUNCTION } from './compose';
import {
  SLACK_CHANNELS_COLLECTION,
  SLACK_CHANNEL_EDGES,
  SLACK_CHANNEL_EDGE_NAMES,
  SLACK_CHANNEL_TYPE_ID,
  SLACK_MESSAGE_CHANNEL_EDGE,
  SLACK_MESSAGE_CHANNEL_EDGE_NAME,
  SLACK_MESSAGE_THREAD_EDGES,
  SLACK_MESSAGE_THREAD_EDGE_NAMES,
  SLACK_USERS_COLLECTION,
  SLACK_USER_TYPE_ID,
  describeChannel,
  describeUser,
  normalizeChannel,
  normalizeUser,
  readChannelField,
  readGraphEntryPoints,
  readUserField,
  SLACK_CHANNEL_MESSAGES_CAPABILITY,
  SLACK_MESSAGE_TIMESTAMP_NAME,
  type SlackChannelRecord,
  type SlackUserRecord,
} from './read_graph';
import { downloadSlackFile, type SlackDownload } from './file_bodies';
import { DEFAULT_SLACK_READ_LIMITS, SlackPageLimitError, pastTheCeiling, readAllPages, readAllUsers, readChannelMemberIds, repeatedCursor, type SlackReadLimits } from './paged_reads';
import { SLACK_ADAPTER_TYPE } from './types';
import { relatedWithFields, uniformWalk, type HeldValue } from 'module-kit/adapter/hop';

/**
 * What the adapter reaches Slack and the host through. The host decides
 * which workspace token an install speaks with and serves what a module
 * cannot do alone: the model the composition function writes with, and the
 * bytes of a file another system owns.
 */
export interface SlackSources extends SlackWriteHost {
  /** The workspace's client; null when no usable credential is reachable.
   *  The read paths that need one answer nothing without it. */
  client(): Promise<SlackAPIClient | null>;
  /** Why `client` gave none, for the error a call that needs one raises. */
  missingClient(op: string): string;
  /** The tenant, on log lines. */
  tenant: string;
  /** The host's name for the install's credential, which a file's source
   *  carries so the host redeems it on this same install. */
  credentialRef?: string;
  log: ModuleLog;
  /** The composition function's model: the composed mrkdwn for a brief. */
  compose(args: { instructions: string; data: unknown[] }): Promise<string>;
}

import { isNaturalOrder } from 'engine-contracts/expression/expression';
export { SLACK_ADAPTER_TYPE } from './types';

/** Single source entry-point type id — a Slack message in a channel. */
export const SLACK_MESSAGE_TYPE_ID = 'slack:message';

/** Every parent-anchored write needs the parent's channel, and every way a
 *  Slack Message position is minted carries one — so its absence is a broken
 *  parent, not a missing field, and says so identically for both writes. */
const NO_PARENT_CHANNEL = (op: string): string =>
  `SlackAdapter.createRecord(${op}): the parent message carries no channel — ` +
  'its parent data must include `channel` (position/event) or `channelId` (write handle).';

/**
 * A reaction added to a message: what arrives on its `Reactions`, and what a
 * write along that edge adds. The reacted message, the channel, and the
 * reactor are all reachable as edges.
 */
export const SLACK_REACTION_TYPE_ID = 'slack:reaction';

/** Edge ids on a Slack Reaction — the up-hops to the message it's on, the
 *  channel it's in, and the user who added it. */
export const SLACK_REACTION_EDGES = {
  message: 'message',
  channel: 'channel',
  reactor: 'reactor',
} as const;

/** Their NATURAL names — Title Case, the one convention across every adapter
 *  surface (the ids above stay internal `getRelated` currency). */
export const SLACK_REACTION_EDGE_NAMES = {
  message: 'Message',
  channel: 'Channel',
  reactor: 'Reactor',
} as const;

/** A field's value, held on the position or still to ask Slack for. */
type FieldReading = { value: unknown } | { ask: () => Promise<unknown> };

/** Which of the connection's two clients a lookup goes through: the bounded one a delivery's arrival is built with, or the ordinary one a run reads a field with, which asks again after a failure and waits out a rate limit. */
type LookupClient = 'lookups' | 'api';

/** The shape of `conversations.list` this adapter depends on — the channels
 *  page plus the cursor that drives pagination (`response_metadata.next_cursor`). */
type SlackConversationsList = (
  args: Record<string, unknown>,
) => Promise<{ channels?: unknown[]; response_metadata?: { next_cursor?: string } }>;

type SlackConversationsHistory = (
  args: { channel: string; limit: number; cursor?: string; oldest?: string; latest?: string },
) => Promise<{ messages?: unknown[]; response_metadata?: { next_cursor?: string } }>;

/** What one `Messages` hop asks `conversations.history` for (`historyRead`). */
interface HistoryRead {
  client: { api: { conversations: { history: SlackConversationsHistory } } };
  channelId: string;
  window: SlackHistoryWindow;
  cap: number | undefined;
  positions: (messages: unknown[]) => RelatedResult[];
}

/** Where a paged `Messages` walk is: Slack's cursor, and the pages and messages read so far. */
interface HistoryCursor {
  slack?: string;
  pages: number;
  found: number;
}

function historyCursorOf(cursor: unknown): HistoryCursor {
  if (cursor === undefined || cursor === null) return { pages: 0, found: 0 };
  const slack: unknown = typeof cursor === 'object' ? Reflect.get(cursor, 'slack') : undefined;
  const pages: unknown = typeof cursor === 'object' ? Reflect.get(cursor, 'pages') : undefined;
  const found: unknown = typeof cursor === 'object' ? Reflect.get(cursor, 'found') : undefined;
  if (typeof slack !== 'string' || typeof pages !== 'number' || typeof found !== 'number') {
    throw new Error(`SlackAdapter.iterateRelatedPage: a cursor this module did not give (${JSON.stringify(cursor)})`);
  }
  return { slack, pages, found };
}

/** One history request's size. Slack caps `limit` at 1000 but recommends no more than 200. */
const HISTORY_PAGE_SIZE = 200;

type SlackConversationsReplies = (
  args: { channel: string; ts: string; limit: number; cursor?: string },
) => Promise<{ messages?: unknown[]; response_metadata?: { next_cursor?: string } }>;

/** One replies request's size. */
const REPLIES_PAGE_SIZE = 200;

/**
 * Per-attachment record type. One position per file attached to a Slack
 * message; reached by walking the `files` reference off `slack:message`.
 * Mirrors the email adapter's `email:attachment` pattern so the
 * composition materialiser's `getRelated('files', …)` walk has a real
 * destination type to land on (G1 Gap D-1). The descriptor publishes
 * the file's shape — name, contentType, url, size, and the binary
 * handle — without the adapter having to fan out into separate Resource
 * objects at the materialiser layer.
 */
export const SLACK_FILE_TYPE_ID = 'slack:file';

/** The claim Slack vouches for on a sender's address. */
export const SLACK_EMAIL_CLAIM = 'claim:email/address';

/**
 * Field ids on the slack:message descriptor. Stable strings — used by the
 * editor, by `getFieldValue` lookups against the cached event payload, and
 * by tests.
 */
export const SLACK_MESSAGE_FIELDS = {
  id: 'id',
  text: 'text',
  file: 'file',
  user: 'user',
  channel: 'channel',
  timestamp: SLACK_MESSAGE_TIMESTAMP_ID,
  blocks: 'blocks',
  buttons: 'buttons',
  topic: 'topic',
  mentionsApp: 'mentions_app',
  userEmail: 'user_email',
  sentByThisApp: 'sent_by_this_app',
} as const;

/**
 * A press on a message's control: what `await msg-[:Interactions]->` binds.
 * Never listed — Slack keeps no record of presses — only announced, as an
 * interaction payload. Its `Actions` are the controls used, its `By` the
 * member who pressed.
 */
export const SLACK_INTERACTION_TYPE_ID = 'slack:interaction';
export const SLACK_INTERACTION_FIELDS = { id: 'id', at: SLACK_PRESSED_AT_ID, pressedByEmail: 'pressed_by_email' } as const;
export const SLACK_INTERACTION_EDGES = { actions: 'actions', by: 'by', message: 'message' } as const;
export const SLACK_INTERACTION_EDGE_NAMES = { actions: 'Actions', by: 'By', message: 'Message' } as const;

/** One control used in a press: the value it answered with, and its label. */
export const SLACK_ACTION_TYPE_ID = 'slack:action';
export const SLACK_ACTION_FIELDS = { value: 'value', text: 'text' } as const;

/** The listenable edges an `awaitKeys` request may name. */
type SlackListenableEdge =
  | typeof SLACK_MESSAGES_EDGE_NAME
  | typeof SLACK_INTERACTIONS_EDGE_NAME
  | typeof SLACK_REPLIES_EDGE_NAME
  | typeof SLACK_REACTIONS_EDGE_NAME;

/** A listenable edge an `awaitKeys` request names, by its natural name or its
 *  field id; `undefined` for any other edge. */
function listenableEdgeOf(edge: string): SlackListenableEdge | undefined {
  const name = naturalName(edge);
  if (name === SLACK_MESSAGES_EDGE_NAME || edge === SLACK_CHANNEL_EDGES.messages) return SLACK_MESSAGES_EDGE_NAME;
  if (name === SLACK_INTERACTIONS_EDGE_NAME || edge === SLACK_MESSAGE_THREAD_EDGES.interactions) return SLACK_INTERACTIONS_EDGE_NAME;
  if (name === SLACK_REPLIES_EDGE_NAME || edge === SLACK_MESSAGE_THREAD_EDGES.replies) return SLACK_REPLIES_EDGE_NAME;
  if (name === SLACK_REACTIONS_EDGE_NAME || edge === SLACK_MESSAGE_THREAD_EDGES.reactions) return SLACK_REACTIONS_EDGE_NAME;
  return undefined;
}

/**
 * Reference id on slack:message that walks to file records. Per
 * `resources_currency.md`, attachments are normalised to records reached
 * via a regular edge (`msg-[:Files]->{ name, contentType, data }`). The
 * field id is the edge name authors write in TGs.
 */
export const SLACK_MESSAGE_FILES_REFERENCE = 'files';
/** Its NATURAL name — Title Case, the convention across every adapter. */
export const SLACK_MESSAGE_FILES_REFERENCE_NAME = 'Files';

/**
 * Minimal Slack file shape we care about for resource shaping. Mirrors
 * the subset of the Slack `files.info` response the knowledge-pipeline
 * inbound handler relies on; the adapter never round-trips the full
 * payload through the Resource. Adapters can write more into `metadata`
 * as new use-cases emerge.
 */
interface SlackFileRef {
  id?: string;
  name?: string;
  title?: string;
  mimetype?: string;
  url_private?: string;
  url_private_download?: string;
  size?: number;
}

/**
 * Normalised per-file record exposed via `getRelated('files', …)` and
 * read by `getFieldValue` on `slack:file` positions. Field names match
 * the `slack:file` descriptor published by `describe()` (R10) — `name`
 * (not `title`), `contentType` (not `mimetype`), `url` (not the raw
 * Slack URL fields). The raw Slack file ref shape is an inbound-only
 * concern; downstream callers see the normalised projection.
 */
export interface SlackFileRecord {
  id: string;
  name: string;
  contentType: string | null;
  url: string | null;
  size: number | null;
  /**
   * Binary handle slot. Today the adapter doesn't fetch file bytes;
   * downstream consumers that need the raw stream do so via the FILE
   * Resource. `data` is reserved for the binary primitive
   * (resources_currency.md) and kept null at this layer so the shape
   * matches the descriptor.
   */
  data: unknown;
}

/**
 * Minimal Slack message shape we expect to live on the source position's
 * `data` field. The trigger router populates this from the inbound
 * `event_callback.event` payload — the same shape today's
 * `webApi/input.ts` parses.
 */
interface SlackMessageData {
  type?: string;
  text?: string;
  blocks?: unknown;
  user?: string;
  bot_id?: string;
  channel?: string;
  ts?: string;
  thread_ts?: string;
  files?: SlackFileRef[];
}

/**
 * The inner `reaction_added` event a `slack:reaction` position carries on its
 * `data`. `user` is the reactor; `reaction` the emoji name; `item` the message
 * reacted to (its channel + ts); `item_user` the reacted message's author.
 */
interface SlackReactionData {
  user?: string;
  reaction?: string;
  item?: { type?: string; channel?: string; ts?: string };
  item_user?: string;
}

/**
 * The two fields a message and a reaction say of their sender. `User Email`
 * is a claim: Slack signs the delivery and holds the member's profile, so the
 * module vouches for the address as `claim:email/address`. `Sent By This App`
 * is true only when Slack names the app's bot user or bot as the sender, so a
 * person's message is never true.
 */
function senderClaimFields(subject: string): SchemaTypeDescriptor['fields'] {
  return [
    {
      fieldId: SLACK_MESSAGE_FIELDS.userEmail,
      displayName: 'User Email',
      kind: 'string',
      brands: [SLACK_EMAIL_CLAIM],
      mayBeAbsent: true,
      writable: false,
      required: false,
      description:
        `The address Slack holds for the member who sent ${subject}, lower case; null for a member with none and for a bot. ` +
        'A claim Slack vouches for: a plugin function such as a team check accepts it where it refuses plain text.',
    },
    {
      fieldId: SLACK_MESSAGE_FIELDS.sentByThisApp,
      displayName: 'Sent By This App',
      kind: 'boolean',
      writable: false,
      required: false,
      description:
        `Whether this app itself sent ${subject}. A listen that should not hear the app's own posts filters on NOT Sent By This App. ` +
        'False when Slack does not say who the app is.',
    },
  ];
}

export class SlackAdapter extends BaseAdapter {

  /**
   * A delivery as what arrived on the workspace's listenable edges
   * (inbound.ts): each arrival carries the channel (and, for a press, the
   * message) it is under, the channel named from the cached channel read.
   */
  async preprocessInbound(input: {
    raw: unknown;
    checkpoint?: unknown;
  }): Promise<{ events: DiscriminableEvent[]; arrivals?: Arrival[] }> {
    const arrivals = await slackArrivals(input.raw, {
      channelName: (channelId) => this.resolveChannelName(channelId),
      botUserId: () => this.botUserId(),
      botId: () => this.botId(),
      userEmail: (userId) => this.userEmail(userId),
      fileShares: (fileId) => this.fileShares(fileId),
    });
    return { events: [], ...(arrivals.length > 0 ? { arrivals } : {}) };
  }

  readonly adapterType = SLACK_ADAPTER_TYPE;
  readonly supportedTriggers = SLACK_MANIFEST.supportedTriggers;

  constructor(private readonly sources: SlackSources) {
    super();
  }

  private get readLimits(): SlackReadLimits {
    return this.sources.readLimits ?? DEFAULT_SLACK_READ_LIMITS;
  }

  // ── 1. Schema introspection ────────────────────────────────────────────

  async listEntryPoints(): Promise<SchemaEntryPoint[]> {
    return [
      // ONE Slack Message type — writable ONLY along an edge (Channel's
      // `Messages`, a message's `Replies`), never as a top-level create, and
      // reached ONLY under a channel: a channel's `Messages` (its history, and
      // what arrives in it), a message's `Replies`, a reaction's or a press's
      // `Message`. The root lists none ("all Slack messages" is not a read
      // Slack serves; 7_readable_means_readable.md).
      {
        typeId: SLACK_MESSAGE_TYPE_ID,
        displayName: 'Message',
        writable: false,
        readable: false,
      },
      {
        typeId: SLACK_FILE_TYPE_ID,
        displayName: 'File',
        // Reached by walking `slack:message -[:Files]-> slack:file` — no
        // root collection (nothing can list "all Slack files" here).
        writable: false,
        readable: false,
      },
      {
        typeId: SLACK_INTERACTION_TYPE_ID,
        displayName: SLACK_INTERACTION_TYPE_NAME,
        // Reached only by awaiting a message's `Interactions`: Slack keeps
        // no record of a press to list.
        writable: false,
        readable: false,
      },
      {
        typeId: SLACK_ACTION_TYPE_ID,
        displayName: 'Action',
        // Reached along an interaction's `Actions`.
        writable: false,
        readable: false,
      },
      {
        typeId: SLACK_REACTION_TYPE_ID,
        displayName: 'Reaction',
        // Arrives on a message's `Reactions`, or is written along it; "all
        // Slack reactions" is not a read Slack serves, so it is never listed
        // from the root. The reacted message, its channel, and the reactor are
        // all edges off it.
        writable: false,
        readable: false,
      },
      // The read graph (positions-and-edges model): channels and users are
      // stable nouns, collections off the meta root, WHERE-selectable.
      ...readGraphEntryPoints(),
    ];
  }

  /**
   * Slack's root: the two things you can list. Everything that happens — a
   * message, a reply, a reaction, a press — arrives on an edge under a
   * channel or a message, carrying the records above it.
   *
   * `File` is not here — it hangs off a message's `Files` edge, and "all Slack
   * files" is not a read Slack serves.
   */
  private static readonly ROOT: SchemaTypeDescriptor = {
    typeId: META_RECORD_TYPE,
    displayName: 'Slack',
    description:
      'A Slack workspace the connected bot can see. List its `Channels` and ' +
      '`Users`; listen for a message on a channel\'s `Messages`, a reaction on a ' +
      'message\'s `Reactions`, or a press on its `Interactions`.',
    fields: [],
    references: [
      {
        fieldId: SLACK_CHANNELS_COLLECTION,
        targetTypeId: SLACK_CHANNEL_TYPE_ID,
        cardinality: 'many',
        direction: 'outgoing',
        name: SLACK_CHANNELS_COLLECTION,
        description: 'Channels the connected bot can see.',
      },
      {
        fieldId: SLACK_USERS_COLLECTION,
        targetTypeId: SLACK_USER_TYPE_ID,
        cardinality: 'many',
        direction: 'outgoing',
        name: SLACK_USERS_COLLECTION,
        description: 'Members of the workspace.',
      },
    ],
  };

  async edgesFrom(position: SourcePosition): Promise<EdgesFromResult | null> {
    return uniformWalk({
      adapterType: SLACK_ADAPTER_TYPE,
      at: position,
      root: SlackAdapter.ROOT,
      describe: (typeId) => this.describe(typeId),
    });
  }

  async describe(typeRef: string): Promise<SchemaTypeDescriptor | null> {
    // Accept the NATURAL type name (engine / checker currency) or the internal
    // id (resolver build, legacy callers) — `resolveTypeRef` normalizes both.
    const typeId = await this.resolveTypeRef(typeRef);
    if (typeId === SLACK_MESSAGE_TYPE_ID) {
      return {
        typeId: SLACK_MESSAGE_TYPE_ID,
        displayName: 'Message',
        description:
          'A Slack message — what a listen on a channel\'s `Messages` delivers, whole: read ' +
          '`m.Message` straight off it, reply along its `Replies` ' +
          'edge, react to it along its `Reactions` edge. Created only along an ' +
          'edge: post via a Channel\'s `Messages` edge, reply via a message\'s ' +
          '`Replies` edge — the channel and thread come from the parent, never ' +
          'from fields.',
        fields: [
          {
            fieldId: SLACK_MESSAGE_FIELDS.id,
            displayName: 'Id',
            kind: 'string',
            writable: false,
            required: false,
            description: 'Names this message in its workspace: its channel\'s id and its Slack timestamp (`C…:1700000000.000100`).',
          },
          {
            fieldId: SLACK_MESSAGE_FIELDS.text,
            displayName: 'Message',
            kind: 'string',
            writable: true,
            required: false,
            uiHint: 'textarea',
            description:
              'The message body. Required unless a File is attached or Blocks are ' +
              'set (at least one of Message / File / Blocks). Use Slack-native ' +
              'formatting (*bold*, _italic_, <url|text>).',
            functions: [SLACK_MESSAGE_FUNCTION],
          },
          {
            fieldId: SLACK_MESSAGE_FIELDS.file,
            displayName: 'File',
            kind: 'file',
            writable: true,
            // Send-side only: an upload to include with the post. A received
            // message's files are on its `files` edge, never this field —
            // without the flag it leaks as a readable-but-always-null
            // property (the WhatsApp `File` duality, fixed 2026-07-13).
            readable: false,
            required: false,
            description:
              'Optional file to upload with the message — the Message text rides ' +
              'as the file caption, one visible Slack message. Send-side only: a ' +
              'received message\'s files are on its Files edge — read ' +
              '`msg-[:Files]->.File`. A message is one of File, Blocks or Buttons.',
          },
          {
            fieldId: SLACK_MESSAGE_FIELDS.blocks,
            displayName: 'Blocks',
            kind: 'json',
            // A LIST of blocks — many-cardinality so the projected field type is
            // `list<…>` and the engine passes the author's list literal through as
            // an array, verbatim, straight onto `chat.postMessage`'s `blocks`.
            // Without it json→scalar text would flatten the list to one string.
            cardinality: 'many',
            // Send-side only: interactive Block Kit content on the posted
            // message. A received message never has this, so it must never read
            // back as a property (the same File duality fix, 2026-07-13).
            writable: true,
            readable: false,
            required: false,
            description:
              'Slack Block Kit blocks, exactly as in Slack\'s docs — assembled ' +
              'verbatim and passed through (no wrapping, no typed shape here; a ' +
              'malformed block surfaces as a loud Slack error at run time). For ' +
              'plain buttons write Buttons instead. A press on any control in the ' +
              'blocks arrives on the message\'s Interactions, its value in the ' +
              'Action\'s Value: a button\'s or option\'s `value`, a picker\'s pick. ' +
              'Build strings with "${…}" interpolation (never `+`, which is ' +
              'numeric addition). A message is one of File, Blocks or Buttons.',
          },
          {
            fieldId: SLACK_MESSAGE_FIELDS.buttons,
            displayName: 'Buttons',
            kind: 'json',
            // A list of `{ Text, Value }`: each a button under the Message
            // text. A press arrives on the message's `Interactions`, and its
            // Action's `Value` is typed by the Values written here
            // (`literalsFrom` on `Interactions`).
            cardinality: 'many',
            writable: true,
            readable: false,
            required: false,
            description:
              'Buttons under the Message text, each `{ Text: "Approve", Value: "approve" }`: ' +
              'Text is the label, Value what a press answers with. Wait for a press with ' +
              '`await msg-[:Interactions]->`; `only(press-[:Actions]->)?.Value` is one of the ' +
              'Values written. Needs Message text; never with File or Blocks.',
          },
          {
            fieldId: SLACK_MESSAGE_FIELDS.user,
            displayName: 'User',
            kind: 'string',
            writable: false,
            required: false,
          },
          {
            fieldId: SLACK_MESSAGE_FIELDS.channel,
            displayName: 'Channel',
            kind: 'string',
            writable: false,
            required: false,
            description: 'The C… channel id (read-only — a post is written along a Channel\'s `Messages` edge).',
          },
          {
            fieldId: SLACK_MESSAGE_FIELDS.timestamp,
            displayName: SLACK_MESSAGE_TIMESTAMP_NAME,
            // A real instant, not the raw `ts` string — so a movement can
            // compare it to `@current_date` or ask for `WITHIN 7d` and have
            // Slack itself narrow the fetch (see `channelMessages`). The raw
            // `ts` stays the record's identity and thread anchor internally.
            kind: 'date',
            writable: false,
            required: false,
            description: 'When the message was posted.',
            capability: {
              filterOperators: ['gt', 'gte', 'lt', 'lte', 'within'],
              // `conversations.history` takes a window, never a sort order —
              // it always answers newest-first.
              orderable: false,
            },
          },
          {
            fieldId: SLACK_MESSAGE_FIELDS.topic,
            displayName: 'Topic',
            kind: 'string',
            // Written only with Buttons, read on every message: a press
            // carries its message's Topic, so a listen's filter on it is
            // judged on the press itself.
            writable: true,
            required: false,
            description:
              'A marker of your own for a message with Buttons (`Topic: "lunch-poll"`), so a ' +
              'listen can tell its presses from other messages\' presses: ' +
              '`listen to chat-[:Channels]->-[m:Messages WHERE m.Topic == "lunch-poll"]->-[:Interactions]->`. ' +
              'Only a message with Buttons takes one: Slack keeps no other data on a message that ' +
              'comes back with a press, so the Topic is stored as the id of the block its buttons ' +
              'sit in (`lf:<topic>`), and read back from there — on the pressed message and on a ' +
              'listed one alike. It is written only with Buttons, and block ids starting `lf:` are ' +
              'reserved for it: a message whose own Blocks use one is refused.',
          },
          {
            fieldId: SLACK_MESSAGE_FIELDS.mentionsApp,
            displayName: 'Mentions App',
            kind: 'boolean',
            writable: false,
            required: false,
            description:
              'Whether the message @-mentions the connected app: ' +
              '`listen to chat-[:Channels]->-[m:Messages WHERE m.`Mentions App` == true]->` runs when somebody asks it something.',
          },
          ...senderClaimFields('the message'),
        ],
        // Files reach the source graph as a regular outgoing many-edge:
        // one `slack:file` position per attachment. The composition
        // materialiser walks `slack:message -[:Files]-> slack:file` via
        // `getRelated` and the editor's edge picker reads this reference
        // to enumerate the available walks. The file payload surfaces as
        // field reads on the `slack:file` record (via `getFieldValue`),
        // and the message body via the `Message` field.
        references: [
          {
            fieldId: SLACK_MESSAGE_FILES_REFERENCE,
            targetTypeId: SLACK_FILE_TYPE_ID,
            cardinality: 'many',
            direction: 'outgoing',
            name: SLACK_MESSAGE_FILES_REFERENCE_NAME,
            // Read-only: Slack attaches a message's files itself; a send's
            // upload is the message's own `File` field, never a created child.
            writable: false,
            // The message payload carries its files as an array and
            // `getRelated` walks it in place — so they come back in the order
            // the message attached them.
            sequenced: 'document',
          },
          // A thread is the `Replies` edge — a reply is CREATED along it (post a
          // thread reply), READABLE (a bare `m-[:Replies]->` reads the replies
          // posted so far, oldest first), AND LISTENABLE: Slack's Events API
          // announces each reply, so `await m-[:Replies]->` takes the first
          // reply already there or else the next to arrive. A deleted message
          // ends its thread's waits empty. No cursor: an announcement missed
          // is not listed back, though the listing still finds the reply.
          // A reply is announced with the channel it is in, as a message is,
          // not with its root's text: it carries the channel only.
          {
            fieldId: SLACK_MESSAGE_THREAD_EDGES.replies,
            targetTypeId: SLACK_MESSAGE_TYPE_ID,
            cardinality: 'many',
            direction: 'outgoing',
            name: SLACK_MESSAGE_THREAD_EDGE_NAMES.replies,
            writable: true,
            listenable: true,
            carries: [SLACK_CHANNELS_COLLECTION],
            cursor: false,
            // No identity field: a reply's record id, `channel:ts`, names it
            // both listed and announced. Its `Timestamp` reads as an instant
            // to the millisecond, which two replies can share.
            // `conversations.replies` answers oldest-first and the hop only
            // drops the root message from that page — it never reorders.
            sequenced: 'chronological',
          },
          // A press on one of the message's controls (its Buttons, or a
          // control in its Blocks). Announced only: Slack posts each press as
          // an interaction payload and keeps no list of them. The `Value` of
          // its `Actions` takes the Values the message's Buttons were written
          // with, so a comparison against a value never offered is refused.
          {
            fieldId: SLACK_MESSAGE_THREAD_EDGES.interactions,
            targetTypeId: SLACK_INTERACTION_TYPE_ID,
            cardinality: 'many',
            direction: 'outgoing',
            name: SLACK_MESSAGE_THREAD_EDGE_NAMES.interactions,
            writable: false,
            readable: false,
            listenable: true,
            // Slack posts every press to the app's one interactivity URL.
            delivery: 'connection',
            // A press comes with the message pressed, its blocks included, so
            // it carries that message (its `Topic`, when it was written with
            // one) and the channel it is in.
            carries: [SLACK_CHANNELS_COLLECTION, SLACK_CHANNEL_EDGE_NAMES.messages],
            cursor: false,
            // The press's `trigger_id`, which Slack issues once per press.
            identity: 'Id',
            literalsFrom: [{ at: [SLACK_INTERACTION_EDGE_NAMES.actions, 'Value'], from: 'Buttons[].Value' }],
            description:
              'A press on one of this message\'s Buttons (or a control in its Blocks): ' +
              '`await msg-[:Interactions]->` waits for the next one, and ' +
              '`listen to chat-[:Channels]->-[m:Messages WHERE m.Topic == "lunch-poll"]->-[:Interactions]->` ' +
              'runs once per press on any message written with that Topic.',
          },
          // React to the message you were handed: `write msg-[:Reactions]-> {
          // Emoji: "eyes" }`. Channel + ts come from the parent position, the
          // same way `Replies` takes its thread from the parent — nothing about
          // WHICH message a reaction lands on is ever a field.
          //
          // Not READABLE, deliberately. Slack does put a `reactions` array on
          // `conversations.history` / `.replies` items, but a message that
          // arrived carries no reactions at all. A readable edge would
          // therefore answer honestly off a traversed message and silently
          // empty off the delivered one, and the only fix is a `reactions.get`
          // per message, an N+1 this adapter will not add. LISTENABLE, though:
          // Slack's Events API announces each reaction added, with the channel
          // it is in — not the message's text, so a listen cannot filter on
          // the message, only on its channel.
          {
            fieldId: SLACK_MESSAGE_THREAD_EDGES.reactions,
            targetTypeId: SLACK_REACTION_TYPE_ID,
            cardinality: 'many',
            direction: 'outgoing',
            name: SLACK_MESSAGE_THREAD_EDGE_NAMES.reactions,
            writable: true,
            readable: false,
            listenable: true,
            delivery: 'connection',
            carries: [SLACK_CHANNELS_COLLECTION],
            // A reaction is about the message it is on.
            attributes: true,
            cursor: false,
            description:
              'React to this message with an emoji, or hear a reaction added: ' +
              '`listen to chat-[ch:Channels WHERE ch.Name == "deals"]->-[:Messages]->-[:Reactions]->`. ' +
              'A reaction arrives with its channel, not its message, so a listen narrows it by ' +
              'channel; reading a message\'s reactions back is not offered (a call per message).',
          },
          {
            fieldId: SLACK_MESSAGE_THREAD_EDGES.author,
            targetTypeId: SLACK_USER_TYPE_ID,
            cardinality: 'one',
            direction: 'outgoing',
            name: SLACK_MESSAGE_THREAD_EDGE_NAMES.author,
          },
          // The up-hop to the containing Channel — the reverse of
          // `Channel -[Messages]->`. Walk it to post a fresh top-level message
          // back to the channel (`msg-[:Channel]->Messages`, a create along the
          // Channel's own edge) instead of replying in-thread. Distinct
          // namespace from the read-only `Channel` scalar field above.
          {
            fieldId: SLACK_MESSAGE_CHANNEL_EDGE,
            targetTypeId: SLACK_CHANNEL_TYPE_ID,
            cardinality: 'one',
            direction: 'outgoing',
            name: SLACK_MESSAGE_CHANNEL_EDGE_NAME,
          },
        ],
        // Files, Blocks and Buttons are alternative write shapes, one at a
        // time — Slack's upload surface has no blocks, blocks-with-a-file has
        // no single rendering, and Buttons are themselves blocks. Untagged: nothing discriminates which shape a write means,
        // the fields it sets do.
        writeUnion: {
          variants: [
            { name: 'a file post', fields: [SLACK_MESSAGE_FIELDS.text, SLACK_MESSAGE_FIELDS.file] },
            { name: 'an interactive post', fields: [SLACK_MESSAGE_FIELDS.text, SLACK_MESSAGE_FIELDS.blocks] },
            { name: 'a post with buttons', fields: [SLACK_MESSAGE_FIELDS.text, SLACK_MESSAGE_FIELDS.buttons, SLACK_MESSAGE_FIELDS.topic] },
          ],
        },
      };
    }
    if (typeId === SLACK_INTERACTION_TYPE_ID) {
      return {
        typeId: SLACK_INTERACTION_TYPE_ID,
        displayName: SLACK_INTERACTION_TYPE_NAME,
        description:
          'Someone pressing a button (or using another control) on a message — what ' +
          '`await msg-[:Interactions]->` binds, and what a listen on a message\'s `Interactions` ' +
          'runs on. `Actions` are the controls used, `By` the member who pressed, `Message` the message pressed.',
        fields: [
          {
            fieldId: SLACK_INTERACTION_FIELDS.id,
            displayName: 'Id',
            kind: 'string',
            writable: false,
            required: true,
            description: 'Names this press (Slack\'s trigger id).',
          },
          {
            fieldId: SLACK_INTERACTION_FIELDS.at,
            displayName: 'At',
            kind: 'date',
            writable: false,
            required: false,
            description: 'When the press was made.',
          },
          {
            fieldId: SLACK_INTERACTION_FIELDS.pressedByEmail,
            displayName: 'Pressed By Email',
            kind: 'string',
            brands: [SLACK_EMAIL_CLAIM],
            mayBeAbsent: true,
            writable: false,
            required: false,
            description:
              'The address Slack holds for the member who pressed, lower case; null for a member with none. ' +
              'A claim Slack vouches for: a plugin function such as a team check accepts it where it refuses plain text.',
          },
        ],
        references: [
          {
            fieldId: SLACK_INTERACTION_EDGES.actions,
            targetTypeId: SLACK_ACTION_TYPE_ID,
            cardinality: 'many',
            direction: 'outgoing',
            name: SLACK_INTERACTION_EDGE_NAMES.actions,
            writable: false,
            // In the order the payload lists them.
            sequenced: 'document',
            description: 'The controls used — one for a button press.',
          },
          {
            fieldId: SLACK_INTERACTION_EDGES.by,
            targetTypeId: SLACK_USER_TYPE_ID,
            cardinality: 'one',
            direction: 'outgoing',
            name: SLACK_INTERACTION_EDGE_NAMES.by,
            writable: false,
            description: 'The member who pressed.',
          },
          {
            fieldId: SLACK_INTERACTION_EDGES.message,
            targetTypeId: SLACK_MESSAGE_TYPE_ID,
            cardinality: 'one',
            direction: 'outgoing',
            name: SLACK_INTERACTION_EDGE_NAMES.message,
            writable: false,
            description: 'The message pressed, as Slack sent it with the press: its text, its `Timestamp`, its `Topic`.',
          },
        ],
      };
    }
    if (typeId === SLACK_ACTION_TYPE_ID) {
      return {
        typeId: SLACK_ACTION_TYPE_ID,
        displayName: 'Action',
        description: 'One control used in a press: the value it answered with, and its label.',
        fields: [
          {
            fieldId: SLACK_ACTION_FIELDS.value,
            displayName: 'Value',
            kind: 'string',
            writable: false,
            required: false,
            description:
              'What the control answered: a button\'s Value (one of the Buttons written), ' +
              'a select\'s chosen option value, a picker\'s date or time.',
          },
          {
            fieldId: SLACK_ACTION_FIELDS.text,
            displayName: 'Text',
            kind: 'string',
            writable: false,
            required: false,
            description: 'The label of the button, or of the option chosen.',
          },
        ],
        references: [],
      };
    }
    if (typeId === SLACK_CHANNEL_TYPE_ID) {
      return this.withLiveChannelKnownValues(
        describeChannel({ messageTypeId: SLACK_MESSAGE_TYPE_ID }),
      );
    }
    if (typeId === SLACK_USER_TYPE_ID) {
      return describeUser();
    }
    if (typeId === SLACK_FILE_TYPE_ID) {
      return {
        typeId: SLACK_FILE_TYPE_ID,
        displayName: 'File',
        fields: [
          { fieldId: 'id', displayName: 'File Id', kind: 'string', writable: false, required: true },
          { fieldId: 'name', displayName: 'Name', kind: 'string', writable: false, required: true },
          { fieldId: 'contentType', displayName: 'Content Type', kind: 'string', writable: false, required: false },
          { fieldId: 'url', displayName: 'URL', kind: 'string', writable: false, required: false },
          { fieldId: 'size', displayName: 'Size', kind: 'number', writable: false, required: false },
          // Binary handle (the File primitive per
          // resources_currency.md). E5 (wave-2) widened SchemaFieldKind
          // to include `file` so the editor can recognise File-typed
          // expressions (e.g., `msg-[:Files]->.data`) and route them
          // only into File-typed target fields.
          { fieldId: 'data', displayName: 'File', kind: 'file', writable: false, required: false },
        ],
        references: [],
      };
    }
    if (typeId === SLACK_REACTION_TYPE_ID) {
      return {
        typeId: SLACK_REACTION_TYPE_ID,
        displayName: 'Reaction',
        description:
          'An emoji reaction added to a message: what a listen on a message\'s `Reactions` runs on. ' +
          'Walk `Message` to ' +
          'the message it\'s on, `Channel` to the channel, `Reactor` to the user. ' +
          'Also the reaction WRITE: created along a message\'s `Reactions` edge, ' +
          'which is how a movement reacts to the message it was handed.',
        fields: [
          {
            fieldId: 'emoji',
            displayName: 'Emoji',
            kind: 'string',
            writable: true,
            required: true,
            description:
              'The reaction emoji name (e.g. "thumbsup"), without colons. On a ' +
              'write along `msg-[:Reactions]->`: the single emoji to react with — ' +
              'required.',
          },
          {
            fieldId: 'channel',
            displayName: 'Channel',
            kind: 'string',
            writable: false,
            required: false,
            description: 'The C… channel id the reaction is in (read-only — walk the `Channel` edge for the Channel node).',
          },
          {
            fieldId: 'reactor',
            displayName: 'Reactor',
            kind: 'string',
            writable: false,
            required: false,
            description: 'The U… id of the user who added the reaction (read-only — walk the `Reactor` edge for the User node).',
          },
          ...senderClaimFields('the reaction'),
        ],
        references: [
          // The message the reaction is on — a real Slack Message (read its
          // text, walk to its author, reply to it, …).
          {
            fieldId: SLACK_REACTION_EDGES.message,
            targetTypeId: SLACK_MESSAGE_TYPE_ID,
            cardinality: 'one',
            direction: 'outgoing',
            name: SLACK_REACTION_EDGE_NAMES.message,
          },
          // The channel the reaction is in.
          {
            fieldId: SLACK_REACTION_EDGES.channel,
            targetTypeId: SLACK_CHANNEL_TYPE_ID,
            cardinality: 'one',
            direction: 'outgoing',
            name: SLACK_REACTION_EDGE_NAMES.channel,
          },
          // The user who added the reaction.
          {
            fieldId: SLACK_REACTION_EDGES.reactor,
            targetTypeId: SLACK_USER_TYPE_ID,
            cardinality: 'one',
            direction: 'outgoing',
            name: SLACK_REACTION_EDGE_NAMES.reactor,
          },
        ],
      };
    }
    return null;
  }

  // ── 2. Entity resolution ──────────────────────────────────────────────
  // Inherits BaseAdapter's linked-object id match — the Slack message `ts`
  // is the stable record id and the webhook bridge writes it to
  // linked_object.external_id.

  // ── 3. Field-level access ─────────────────────────────────────────────
  //
  // Two position kinds carry Slack message data:
  //
  //   • `external-record` — what R4a originally shipped; constructed by
  //     unit-test fixtures and by callers that materialise positions
  //     from cached payloads.
  //   • `webhook-event` — what I1's production webhook bridge constructs
  //     and what R6's composition materialiser seeds via
  //     `seedRootPositionFromTrigger`. The `data` is the inner Slack
  //     `event_callback.event` object — same shape, same scalar fields.
  //
  // Both arms read from `position.data` with the same `SlackMessageData`
  // projection; the message-scalar reads are identical. Per-file reads
  // are gated on `recordType === SLACK_FILE_TYPE_ID` (only reachable via
  // the `external-record` arm — `getRelated('files', …)` returns
  // webhook-event-kind file positions; this method also accepts file
  // reads off those, see below).

  async getFieldValue(input: GetFieldValueInput): Promise<unknown> {
    if (input.position.adapterType !== this.adapterType) {
      throw new Error(
        `SlackAdapter.getFieldValue received a position from a different adapter ('${input.position.adapterType}').`,
      );
    }
    const reading = await this.fieldReading(input);
    return 'ask' in reading ? reading.ask() : reading.value;
  }

  /**
   * What a record's list answer carries for each field the request names: the
   * value `getFieldValue` would answer, for every field read off data the
   * position holds. A field whose reader asks Slack is left out, and so is one
   * the reader refuses (a name the program reads only on another branch): the
   * engine asks, and the refusal, if the read is real, is `getFieldValue`'s.
   */
  private async relatedWithHeldFields(input: GetRelatedInput, related: RelatedResult[]): Promise<RelatedResult[]> {
    const asked = input.fields;
    if (asked === undefined || asked.length === 0) return related;
    const answered: RelatedResult[] = [];
    for (const item of related) {
      const held: Record<string, HeldValue> = {};
      for (const fieldId of asked) {
        held[fieldId] = await this.fieldReading({ position: item.position, fieldId }).then(
          (reading) => ('ask' in reading ? undefined : { value: reading.value }),
          () => undefined,
        );
      }
      answered.push({ ...item, ...relatedWithFields(item.position, { asked, held: (fieldId) => held[fieldId] }) });
    }
    return answered;
  }

  /**
   * A field's value: the one `getFieldValue` answers, held (read off the
   * position's own data) or still to ask Slack for. One reader serves both
   * `getFieldValue` and the list answer, so the two cannot differ.
   */
  private async fieldReading(input: GetFieldValueInput): Promise<FieldReading> {
    const payload = positionData(input.position);
    // A TYPED position needs exactly its own type described — whichever branch
    // wins reads a field of it.
    //
    // A TYPELESS one needs the types the branches can still SELECT without
    // being told: the file branch sniffs the payload shape, and everything
    // unmatched falls through to the message type. Scoping those away left the
    // resolver knowing nothing, so every field read off a typeless position
    // drifted — `'Message' is not a known field of 'Message'`, which reads like
    // schema drift and is really an empty resolver.
    //
    // Typeless is not hypothetical: the engine's seed still mints one when
    // neither `surfaceType` nor `rootRecordType` is known (`run.ts`, where
    // typeless-at-seed is documented as a normal intermediate state). The guard
    // for it lives at the RESOLUTION boundary, which is a reason to describe
    // what resolution needs — not a reason to starve it.
    const resolver = await this.resolver({
      types:
        input.position.recordType !== null
          ? [input.position.recordType]
          : [SLACK_MESSAGE_TYPE_ID, SLACK_FILE_TYPE_ID],
    });

    // slack:file positions (reached via `getRelated('files', …)` with a null
    // recordType, or via `#resources` with the slack:file id) carry a per-file
    // record on `data`. The program names the field by its NATURAL displayName
    // (`Name`, `Content Type`); resolve it to the internal field id
    // `readSlackFileField` keys by, against the slack:file type's natural name.
    if (
      input.position.recordType === SLACK_FILE_TYPE_ID
      || input.position.recordType === resolver.naturalTypeName(SLACK_FILE_TYPE_ID)
      || isSlackFileRecord(payload)
    ) {
      const fileFieldId = resolver.fieldId(
        naturalName(resolver.naturalTypeName(SLACK_FILE_TYPE_ID)),
        naturalName(input.fieldId),
      );
      // The `File` (`data`) field is the binary primitive — a `FileRef`
      // descriptor redeemed via the bot credential (the same FileRef the
      // retired input-side `_resources` bundle built). This is what
      // `msg-[:Files]->.\`File\`` evaluates so file bytes reach extraction /
      // carry-forward.
      if (fileFieldId === 'data') {
        return { ask: async () => this.slackFileRef(payload as SlackFileRecord | null) };
      }
      return { value: readSlackFileField(payload as SlackFileRecord | null, fileFieldId) };
    }

    // Channel / user positions (the read graph) — stamped with the natural
    // type name by the collection/edge reads below.
    if (this.isRecordOfType(input.position.recordType, SLACK_CHANNEL_TYPE_ID, resolver)) {
      const fieldId = resolver.fieldId(
        naturalName(resolver.naturalTypeName(SLACK_CHANNEL_TYPE_ID)),
        naturalName(input.fieldId),
      );
      return { value: readChannelField(payload as SlackChannelRecord | null, fieldId) };
    }
    if (this.isRecordOfType(input.position.recordType, SLACK_USER_TYPE_ID, resolver)) {
      const fieldId = resolver.fieldId(
        naturalName(resolver.naturalTypeName(SLACK_USER_TYPE_ID)),
        naturalName(input.fieldId),
      );
      return { value: readUserField(payload as SlackUserRecord | null, fieldId) };
    }

    // A slack:reaction position. `data` is the inner `reaction_added` event —
    // emoji on `reaction`, reactor on `user`, channel on `item.channel`. The
    // reacted message's `item.ts` is kept on the payload for the `Message` edge
    // but is not a field (no value to the author).
    if (this.isRecordOfType(input.position.recordType, SLACK_REACTION_TYPE_ID, resolver)) {
      const fieldId = resolver.fieldId(
        naturalName(resolver.naturalTypeName(SLACK_REACTION_TYPE_ID)),
        naturalName(input.fieldId),
      );
      const reaction = (payload ?? {}) as SlackReactionData;
      switch (fieldId) {
        case 'emoji':
          return { value: reaction.reaction ?? null };
        case 'channel':
          return { value: reaction.item?.channel ?? null };
        case 'reactor':
          return { value: reaction.user ?? null };
        case SLACK_MESSAGE_FIELDS.userEmail:
          return { ask: async () => (reaction.user === undefined ? null : ((await this.userEmail(reaction.user, 'api'))?.email ?? null)) };
        case SLACK_MESSAGE_FIELDS.sentByThisApp:
          return { ask: async () => this.sentByThisApp(reaction, 'api') };
        default:
          return { value: null };
      }
    }

    // A press (an `Interaction`, landed off a message's `Interactions`) and
    // the controls it used (`Action`s): their data is what the interaction
    // payload carried (inbound.ts `SlackInteractionData`).
    if (this.isRecordOfType(input.position.recordType, SLACK_INTERACTION_TYPE_ID, resolver)) {
      const fieldId = resolver.fieldId(
        naturalName(resolver.naturalTypeName(SLACK_INTERACTION_TYPE_ID)),
        naturalName(input.fieldId),
      );
      const press = (payload ?? {}) as Partial<SlackInteractionData>;
      switch (fieldId) {
        case SLACK_INTERACTION_FIELDS.id:
          return { value: press.id ?? null };
        case SLACK_INTERACTION_FIELDS.at:
          return { value: isoInstantFromSlackTs(press.at ?? undefined) };
        case SLACK_INTERACTION_FIELDS.pressedByEmail: {
          const userId = press.user?.id;
          return { ask: async () => (userId === undefined ? null : ((await this.userEmail(userId, 'api'))?.email ?? null)) };
        }
        default:
          return { value: null };
      }
    }
    if (this.isRecordOfType(input.position.recordType, SLACK_ACTION_TYPE_ID, resolver)) {
      const fieldId = resolver.fieldId(
        naturalName(resolver.naturalTypeName(SLACK_ACTION_TYPE_ID)),
        naturalName(input.fieldId),
      );
      const action = (payload ?? {}) as Partial<SlackActionData>;
      switch (fieldId) {
        case SLACK_ACTION_FIELDS.value:
          return { value: action.value ?? null };
        case SLACK_ACTION_FIELDS.text:
          return { value: action.text ?? null };
        default:
          return { value: null };
      }
    }

    // A slack:message position. Resolve the NATURAL field name to the internal
    // id the payload is keyed by, against the message type's natural name (the
    // read wrapper stamps `position.recordType` with it; a typeless seed uses
    // the message type as-is).
    const fieldId = resolver.fieldId(
      naturalName(input.position.recordType ?? resolver.naturalTypeName(SLACK_MESSAGE_TYPE_ID)),
      naturalName(input.fieldId),
    );
    const data = (payload ?? {}) as SlackMessageData;
    switch (fieldId) {
      case SLACK_MESSAGE_FIELDS.id: {
        const recordId = positionRecordId(input.position);
        if (recordId !== undefined && recordId.includes(':')) return { value: recordId };
        return { value: data.channel !== undefined && data.ts !== undefined ? slackMessageKey(data.channel, data.ts) : null };
      }
      case SLACK_MESSAGE_FIELDS.topic:
        return { value: slackTopicOfBlocks(data.blocks) };
      case SLACK_MESSAGE_FIELDS.mentionsApp:
        return { ask: async () => slackMentionsApp(data, await this.botUserId('api')) };
      case SLACK_MESSAGE_FIELDS.text:
        return { value: data.text ?? null };
      case SLACK_MESSAGE_FIELDS.user:
        return { value: data.user ?? null };
      case SLACK_MESSAGE_FIELDS.userEmail:
        return { ask: async () => (data.user === undefined ? null : ((await this.userEmail(data.user, 'api'))?.email ?? null)) };
      case SLACK_MESSAGE_FIELDS.sentByThisApp:
        return { ask: async () => this.sentByThisApp(data, 'api') };
      case SLACK_MESSAGE_FIELDS.channel:
        return { value: data.channel ?? null };
      case SLACK_MESSAGE_FIELDS.timestamp:
        return { value: isoInstantFromSlackTs(data.ts) };
      default:
        return { value: null };
    }
  }

  // ── 4. Reference traversal (files) ───────────────────────────────────
  //
  // `getRelated('files', …)` fans a slack:message position out into one
  // per-file `slack:file` position (the navigable domain edge). Used by
  // R6's composition materialiser to walk the `slack:message -[:Files]->
  // slack:file` edge.
  //
  // The yielded positions are `kind: 'webhook-event'` so they round-trip
  // through `getFieldValue` on the file branches — same kind as the seed
  // position the composition materialiser starts from.

  async getRelated(input: GetRelatedInput): Promise<RelatedResult[]> {
    return this.relatedWithHeldFields(input, await this.relatedRecords(input));
  }

  private async relatedRecords(input: GetRelatedInput): Promise<RelatedResult[]> {
    if (input.direction !== 'outgoing') {
      throw new Error(
        `SlackAdapter.getRelated only supports outgoing direction (incoming traversal isn't supported by Slack's webhook contract).`,
      );
    }
    if (input.position.adapterType !== this.adapterType) {
      throw new Error(
        `SlackAdapter.getRelated received a position from a different adapter ('${input.position.adapterType}').`,
      );
    }

    const payload = positionData(input.position);
    const resolver = await this.resolver();

    // Meta root → collections: `slk-[c:Channels]->` / `slk-[u:Users]->`.
    // The engine passes the authored collection name through as the fieldId.
    if (input.position.recordType === META_RECORD_TYPE) {
      const collection = naturalName(input.fieldId);
      if (collection === SLACK_CHANNELS_COLLECTION || collection === 'Channel') {
        return this.listChannelPositions();
      }
      if (collection === SLACK_USERS_COLLECTION || collection === 'User') {
        return this.listUserPositions();
      }
      return [];
    }

    // Per-file positions don't fan out further — no outbound edges on
    // slack:file (reached via the null-recordType fan-out or the slack:file id
    // from `#resources`). Anything asked of a file position is a no-op.
    if (
      input.position.recordType === SLACK_FILE_TYPE_ID
      || input.position.recordType === resolver.naturalTypeName(SLACK_FILE_TYPE_ID)
      || isSlackFileRecord(payload)
    ) {
      return [];
    }

    // Channel positions: `Messages` (readable history) and `Members`.
    if (this.isRecordOfType(input.position.recordType, SLACK_CHANNEL_TYPE_ID, resolver)) {
      const edgeId = await this.resolveEdgeReadId(input.position.recordType, input.fieldId);
      const channel = payload as SlackChannelRecord | null;
      if (!channel?.id) return [];
      if (edgeId === SLACK_CHANNEL_EDGES.messages) return this.channelMessages(channel.id, input);
      if (edgeId === SLACK_CHANNEL_EDGES.members) return this.channelMembers(channel.id);
      return [];
    }

    // User positions carry no outgoing edges.
    if (this.isRecordOfType(input.position.recordType, SLACK_USER_TYPE_ID, resolver)) {
      return [];
    }

    // A slack:reaction position: hop to the message it's on, the channel it's
    // in, or the user who added it. Each resolves honestly (yields [] when the
    // reacted message / channel / user can't be resolved).
    if (this.isRecordOfType(input.position.recordType, SLACK_REACTION_TYPE_ID, resolver)) {
      const edgeId = await this.resolveEdgeReadId(input.position.recordType, input.fieldId);
      const reaction = (payload ?? {}) as SlackReactionData;
      if (edgeId === SLACK_REACTION_EDGES.message) return this.reactedMessage(reaction);
      if (edgeId === SLACK_REACTION_EDGES.channel) {
        return this.messageChannel({ channel: reaction.item?.channel });
      }
      if (edgeId === SLACK_REACTION_EDGES.reactor) {
        return this.messageAuthor({ user: reaction.user });
      }
      return [];
    }

    // A press: the controls it used, in the payload's order, and the member
    // who pressed (users.info, as a message's author).
    if (this.isRecordOfType(input.position.recordType, SLACK_INTERACTION_TYPE_ID, resolver)) {
      const edgeId = await this.resolveEdgeReadId(input.position.recordType, input.fieldId);
      const press = (payload ?? {}) as Partial<SlackInteractionData>;
      if (edgeId === SLACK_INTERACTION_EDGES.actions) {
        const naturalAction = resolver.naturalTypeName(SLACK_ACTION_TYPE_ID);
        return (press.actions ?? []).map((action) => ({
          position: makeUnstablePosition({ adapterType: this.adapterType, recordType: naturalAction, data: action }),
        }));
      }
      if (edgeId === SLACK_INTERACTION_EDGES.by) return this.messageAuthor({ user: press.user?.id });
      if (edgeId === SLACK_INTERACTION_EDGES.message) return this.pressedMessage(press);
      return [];
    }
    if (this.isRecordOfType(input.position.recordType, SLACK_ACTION_TYPE_ID, resolver)) {
      return [];
    }

    // A slack:message position. Resolve the NATURAL edge name to this adapter's
    // read currency (for slack the reference `name` IS the fieldId, so it's
    // identity, but resolve it uniformly so drift on a mistyped edge is loud).
    const edgeId = await this.resolveEdgeReadId(input.position.recordType, input.fieldId);
    if (edgeId === SLACK_MESSAGE_THREAD_EDGES.replies) {
      return this.messageReplies(input.position);
    }
    if (edgeId === SLACK_MESSAGE_THREAD_EDGES.author) {
      return this.messageAuthor((payload ?? {}) as SlackMessageData);
    }
    if (edgeId === SLACK_MESSAGE_CHANNEL_EDGE) {
      return this.messageChannel((payload ?? {}) as SlackMessageData);
    }
    if (edgeId !== SLACK_MESSAGE_FILES_REFERENCE) {
      return [];
    }

    const data = (payload ?? {}) as SlackMessageData;
    const files = data.files ?? [];
    // NAME THE TYPE. These are slack:file positions and this method knows it —
    // minting them typeless made every consumer re-derive the fact, which
    // `getFieldValue` did by SNIFFING THE PAYLOAD SHAPE (`isSlackFileRecord`).
    // A shape check standing in for a type is a guess that happens to be right;
    // stamping the natural name, as every other Slack position already does,
    // makes it a fact.
    const naturalFile = (await this.resolver()).naturalTypeName(SLACK_FILE_TYPE_ID);
    const results: RelatedResult[] = [];
    for (const file of files) {
      if (!file.id) continue;
      const record = normalizeSlackFileRef(file);
      results.push({
        position: makeUnstablePosition({
          adapterType: this.adapterType,
          recordType: naturalFile,
          data: record,
        }),
      });
    }
    return results;
  }

  /** Natural-or-internal record-type match for the read-graph branches. */
  private isRecordOfType(
    recordType: string | null | undefined,
    typeId: string,
    resolver: { naturalTypeName(typeId: string): string },
  ): boolean {
    return recordType === typeId || recordType === resolver.naturalTypeName(typeId);
  }

  // ── 4b. The read graph's client-backed fans ──────────────────────────────
  // Channels and users are stable nouns → stable positions (recordId = the
  // Slack C…/U… id), stamped with their NATURAL type names so field reads
  // resolve without another lookup. All reads go through the bot credential;
  // a missing credential fails loudly (a read the author asked for cannot be
  // silently empty).

  /**
   * List conversations resiliently: Slack rejects the WHOLE call with
   * `missing_scope` when the token lacks `groups:read`, even though
   * `channels:read` alone could list every public channel — so on that error
   * retry public-only. Partial data beats an empty workspace (the prod
   * "adapter sees no channels" class, 2026-07-07). Any final failure is
   * enriched with the fix rather than surfacing as a bare platform error.
   */
  private async listConversationsResilient(client: {
    api: { conversations: { list: SlackConversationsList } };
  }): Promise<{ channels: unknown[]; publicOnly: boolean }> {
    const slackError = (err: unknown): string | undefined =>
      (err as { data?: { error?: string } } | undefined)?.data?.error;
    try {
      return { channels: await this.pageConversations(client, 'public_channel,private_channel'), publicOnly: false };
    } catch (err) {
      if (slackError(err) !== 'missing_scope') throw this.enrichListError(err);
      try {
        return { channels: await this.pageConversations(client, 'public_channel'), publicOnly: true };
      } catch (retryErr) {
        throw this.enrichListError(retryErr);
      }
    }
  }

  /**
   * Page through `conversations.list` following `response_metadata.next_cursor`
   * until it's empty — Slack returns ONE page per call. A workspace with more
   * channels than `channel_pages` allows fails by name: a channel past the
   * cut would otherwise read as "not found".
   */
  private async pageConversations(
    client: { api: { conversations: { list: SlackConversationsList } } },
    types: string,
  ): Promise<unknown[]> {
    return readAllPages<unknown>({
      what: "the workspace's channels",
      setting: 'channel_pages',
      pages: this.readLimits.channelPages,
      read: async (cursor) => {
        const listed = await client.api.conversations.list({ types, limit: 1000, ...(cursor !== undefined ? { cursor } : {}) });
        return { items: listed.channels ?? [], next: listed.response_metadata?.next_cursor };
      },
    });
  }

  private enrichListError(err: unknown): Error {
    const code = (err as { data?: { error?: string } } | undefined)?.data?.error;
    if (code === undefined) return err instanceof Error ? err : new Error(String(err));
    return new Error(
      `Slack couldn't list channels (${code}) — reconnect Slack so the bot token carries ` +
        'the current permissions (channels:read, groups:read).',
    );
  }

  private async listChannelPositions(): Promise<RelatedResult[]> {
    const client = await this.requireSlackApiClient('getRelated(Channels)');
    const resolver = await this.resolver();
    const naturalChannel = resolver.naturalTypeName(SLACK_CHANNEL_TYPE_ID);
    const listed = await this.listConversationsResilient(client);
    const results: RelatedResult[] = [];
    for (const raw of listed.channels) {
      const record = normalizeChannel(raw as Record<string, unknown>);
      if (!record) continue;
      results.push({
        position: makeStablePosition({
          adapterType: this.adapterType,
          recordType: naturalChannel,
          recordId: record.id,
          data: record,
        }),
      });
    }
    return results;
  }

  private async listUserPositions(): Promise<RelatedResult[]> {
    const client = await this.requireSlackApiClient('getRelated(Users)');
    const results: RelatedResult[] = [];
    for (const raw of await readAllUsers({ client, limits: this.readLimits })) {
      if ((raw as { deleted?: boolean }).deleted === true) continue;
      const position = await this.userPosition(normalizeUser(raw as Record<string, unknown>));
      if (position) results.push(position);
    }
    return results;
  }

  private async userPosition(record: SlackUserRecord | null): Promise<RelatedResult | null> {
    if (!record) return null;
    const resolver = await this.resolver();
    return {
      position: makeStablePosition({
        adapterType: this.adapterType,
        recordType: resolver.naturalTypeName(SLACK_USER_TYPE_ID),
        recordId: record.id,
        data: record,
      }),
    };
  }

  /**
   * `press-[:Message]->` — the message pressed, as Slack sent it with the
   * press, in the channel pressed in: nothing is fetched.
   */
  private async pressedMessage(press: Partial<SlackInteractionData>): Promise<RelatedResult[]> {
    const { message, channel } = press;
    const ts = typeof message?.ts === 'string' ? message.ts : undefined;
    if (message === undefined || ts === undefined || channel === undefined) return [];
    const resolver = await this.resolver();
    return [
      {
        position: makeStablePosition({
          adapterType: this.adapterType,
          recordType: resolver.naturalTypeName(SLACK_MESSAGE_TYPE_ID),
          recordId: slackMessageKey(channel, ts),
          data: { ...message, channel },
        }),
      },
    ];
  }

  /**
   * The connected app's bot user — whom a message `Mentions App` names
   * (`<@U…>` in its text). Read with `auth.test` through the bounded lookup
   * client, which caches it; null when it cannot be read.
   */
  private async botUserId(via: LookupClient = 'lookups'): Promise<string | null> {
    const who = await this.lookup('the app\'s bot user (auth.test, Mentions App)', (client) => client[via].auth.test());
    return typeof who?.user_id === 'string' ? who.user_id : null;
  }

  /** The app's bot id, from the same cached `auth.test`: what a `bot_message`
   *  names in place of a user. */
  private async botId(via: LookupClient = 'lookups'): Promise<string | null> {
    const who = await this.lookup('the app\'s bot (auth.test, Sent By This App)', (client) => client[via].auth.test());
    return typeof who?.bot_id === 'string' ? who.bot_id : null;
  }

  /** Whether the app itself sent a message or reaction: false when Slack does
   *  not say who the app is. */
  private async sentByThisApp(sender: { user?: string; bot_id?: string }, via: LookupClient = 'lookups'): Promise<boolean> {
    return slackSentByThisApp(sender, { botUserId: await this.botUserId(via), botId: await this.botId(via) });
  }

  /**
   * The address Slack holds for a member, lower case: what `User Email` says,
   * and the claim a host's `team.isMember` is asked about. Read with
   * `users.info` through the bounded lookup client (the bot token carries the
   * `users:read.email` scope), which caches it. A member with no address
   * gives `{ email: null }`; null is for a lookup that could not be made or
   * failed, which a filter reading the address must not take for "no
   * address".
   */
  private async userEmail(userId: string, via: LookupClient = 'lookups'): Promise<{ email: string | null } | null> {
    const info = await this.lookup(`member ${userId}'s address (users.info, User Email)`, (client) => client[via].users.info({ user: userId }));
    if (info === null) return null;
    const email = info.user?.profile?.email;
    const normalised = typeof email === 'string' ? email.trim().toLowerCase() : '';
    return { email: normalised === '' ? null : normalised };
  }

  /**
   * Resolve a channel id → its name, as an arrival carries its channel: a
   * listen's filter on the channel (`ch.Name IN ["deals"]`) is judged on it.
   * Read with `conversations.info` through the bounded lookup client, which
   * caches it (one call per channel per minute); null when it cannot be read.
   */
  async resolveChannelName(channelId: string): Promise<string | null> {
    const info = await this.lookup(`channel ${channelId}'s name (conversations.info)`, (client) => client.lookups.conversations.info({ channel: channelId }));
    const record = info?.channel ? normalizeChannel(info.channel as Record<string, unknown>) : null;
    return record?.name ?? null;
  }

  /** The messages that share a file, as a reaction on it is placed on them:
   *  read with `files.info` through the bounded lookup client; null when it
   *  cannot be read. */
  private async fileShares(fileId: string): Promise<SlackMessageAt[] | null> {
    const info = await this.lookup(`file ${fileId}'s shares (files.info, a reaction on it)`, (client) => client.lookups.files.info({ file: fileId }));
    return info?.ok === true ? slackFileShares(info.file) : null;
  }

  /** One of a delivery's lookups, bounded by the lookup client: null, said
   *  with what was being read, when there is no client or Slack did not
   *  answer in time. */
  private async lookup<T>(what: string, call: (client: SlackAPIClient) => Promise<T>): Promise<T | null> {
    const client = await this.getSlackApiClient();
    if (!client) return null;
    try {
      return await call(client);
    } catch (err) {
      this.sources.log.warn(`[SlackAdapter] reading ${what} failed`, {
        teamId: this.sources.tenant,
        error: err instanceof Error ? err.message : String(err),
      });
      return null;
    }
  }

  /**
   * `reaction-[m:message]->` — the message a reaction is on. Fetched by ts via
   * `conversations.history` (a one-message window: `latest = oldest = ts,
   * inclusive`). HONEST: no channel/ts, no usable client, or a miss (the message
   * was deleted, or is a thread reply history doesn't surface) yields [].
   */
  private async reactedMessage(reaction: SlackReactionData): Promise<RelatedResult[]> {
    const channelId = reaction.item?.channel;
    const ts = reaction.item?.ts;
    if (!channelId || !ts) return [];
    const client = await this.getSlackApiClient();
    if (!client) return [];
    const resolver = await this.resolver();
    const naturalMessage = resolver.naturalTypeName(SLACK_MESSAGE_TYPE_ID);
    try {
      const history = await client.api.conversations.history({
        channel: channelId,
        latest: ts,
        oldest: ts,
        inclusive: true,
        limit: 1,
      });
      const raw = (history.messages ?? [])[0];
      if (!raw) return [];
      return [
        {
          position: makeStablePosition({
            adapterType: this.adapterType,
            recordType: naturalMessage,
            recordId: `${channelId}:${(raw as { ts?: string }).ts ?? ts}`,
            data: { ...(raw as Record<string, unknown>), channel: channelId },
          }),
        },
      ];
    } catch (err) {
      this.sources.log.warn('[SlackAdapter.getRelated] reacted-message resolution failed', {
        teamId: this.sources.tenant,
        channelId,
        ts,
        error: err instanceof Error ? err.message : String(err),
      });
      return [];
    }
  }

  /** `channel-[m:messages]->` — the channel's readable history (what the bot
   *  can see). Top-of-channel messages only; thread replies live behind each
   *  parent's `Replies` edge. A time bound in the hop's WHERE becomes Slack's
   *  own history window (`oldest`/`latest`) rather than a filter over the
   *  newest 200 — see `historyWindowFromWhere`. */
  private async channelMessages(channelId: string, input: GetRelatedInput): Promise<RelatedResult[]> {
    const read = await this.historyRead(channelId, input);
    return read.positions(await this.pageHistory(read));
  }

  /**
   * One page of a walk. A channel's `Messages` is read one history page per
   * call, so the engine, which applies a WHERE Slack cannot (anything but a
   * time bound), stops at the page that holds the LIMIT's matches instead of
   * the whole history being read first. Any other walk is `getRelated`'s, in
   * one page.
   */
  async iterateRelatedPage(input: GetRelatedInput, cursor?: unknown): Promise<RelatedPage> {
    const channelId = await this.historyHop(input);
    if (channelId === undefined) return { items: await this.getRelated(input) };
    const read = await this.historyRead(channelId, input);
    const page = await this.historyPage(read, historyCursorOf(cursor));
    return {
      items: await this.relatedWithHeldFields(input, read.positions(page.items)),
      ...(page.next !== undefined ? { nextCursor: page.next } : {}),
    };
  }

  /** The channel whose `Messages` this hop walks, when it is one. */
  private async historyHop(input: GetRelatedInput): Promise<string | undefined> {
    if (input.direction !== 'outgoing' || input.position.adapterType !== this.adapterType) return undefined;
    if (!this.isRecordOfType(input.position.recordType, SLACK_CHANNEL_TYPE_ID, await this.resolver())) return undefined;
    if ((await this.resolveEdgeReadId(input.position.recordType, input.fieldId)) !== SLACK_CHANNEL_EDGES.messages) return undefined;
    const channel = positionData(input.position) as SlackChannelRecord | null;
    return channel?.id || undefined;
  }

  /** What one `Messages` hop asks `conversations.history` for, and how a message it answers lands. */
  private async historyRead(channelId: string, input: GetRelatedInput): Promise<HistoryRead> {
    const client = await this.requireSlackApiClient('getRelated(messages)');
    // Scoped to Message: the WHERE names its fields naturally (`Timestamp`),
    // and a bare resolver describes nothing to match them against.
    const resolver = await this.resolver({ types: [SLACK_MESSAGE_TYPE_ID] });
    const naturalMessage = resolver.naturalTypeName(SLACK_MESSAGE_TYPE_ID);
    const isTimestampRead = (name: string) =>
      resolver.tryFieldId(naturalName(naturalMessage), naturalName(name))
        === SLACK_MESSAGE_FIELDS.timestamp;
    const window = historyWindowFromWhere({ where: input.where, isTimestampRead });
    // `conversations.history` answers newest-first and takes no sort order, so
    // a LIMIT is only ours to apply when the hop wants that same order —
    // otherwise the N we kept would be the opposite end from the N the engine
    // is about to take, and the messages the author asked for are simply gone.
    const slackOrder =
      input.orderBy === undefined
      || isNaturalOrder(SLACK_CHANNEL_MESSAGES_CAPABILITY, {
        field: isTimestampRead(input.orderBy.fieldId)
          ? SLACK_MESSAGE_TIMESTAMP_NAME
          : input.orderBy.fieldId,
        direction: input.orderBy.direction,
      });
    return {
      client,
      channelId,
      window,
      cap: slackOrder ? input.limit : undefined,
      positions: (messages) => messages.map((raw) => ({
        position: makeStablePosition({
          adapterType: this.adapterType,
          recordType: naturalMessage,
          recordId: `${channelId}:${(raw as { ts?: string }).ts ?? ''}`,
          // History messages don't carry their channel — inject it so scalar
          // reads (`Channel`) and the `Replies` walk work off the position.
          data: { ...(raw as Record<string, unknown>), channel: channelId },
        }),
      })),
    };
  }

  /**
   * The history pages behind one `Messages` hop: every page, newest first, to
   * the end of the window (or of the channel when the hop has no time bound),
   * or to the program's LIMIT when it gave one in Slack's own order. A read
   * longer than `history_pages` fails by name; it never returns the pages it had.
   */
  private async pageHistory(read: HistoryRead): Promise<unknown[]> {
    const { cap } = read;
    const all = await readAllPages<unknown>({
      what: `the history of channel ${read.channelId}`,
      setting: 'history_pages',
      pages: this.readLimits.historyPages,
      ...(cap !== undefined ? { enough: (count: number) => count >= cap } : {}),
      read: async (cursor) => {
        const page = await read.client.api.conversations.history({
          channel: read.channelId,
          limit: HISTORY_PAGE_SIZE,
          ...read.window,
          ...(cursor !== undefined ? { cursor } : {}),
        });
        return { items: page.messages ?? [], next: page.response_metadata?.next_cursor };
      },
    });
    return cap !== undefined ? all.slice(0, cap) : all;
  }

  /** One page of `pageHistory`, the same ceiling and the same failures, for a caller that pages. */
  private async historyPage(read: HistoryRead, cursor: HistoryCursor): Promise<{ items: unknown[]; next?: HistoryCursor }> {
    const page = await read.client.api.conversations.history({
      channel: read.channelId,
      limit: HISTORY_PAGE_SIZE,
      ...read.window,
      ...(cursor.slack !== undefined ? { cursor: cursor.slack } : {}),
    });
    const messages = page.messages ?? [];
    const pages = cursor.pages + 1;
    const found = cursor.found + messages.length;
    const next = page.response_metadata?.next_cursor;
    if (read.cap !== undefined && found >= read.cap) return { items: messages.slice(0, read.cap - cursor.found) };
    if (next === undefined || next === '') return { items: messages };
    const what = `the history of channel ${read.channelId}`;
    if (next === cursor.slack) throw repeatedCursor({ what, pages, items: found });
    const allowed = this.readLimits.historyPages;
    if (pages >= allowed) throw pastTheCeiling({ what, setting: 'history_pages', pages: allowed, items: found });
    return { items: messages, next: { slack: next, pages, found } };
  }

  private async channelMembers(channelId: string): Promise<RelatedResult[]> {
    const client = await this.requireSlackApiClient('getRelated(members)');
    const memberIds = new Set(await readChannelMemberIds({ client, channelId, limits: this.readLimits }));
    if (memberIds.size === 0) return [];
    // One users.list (client-cached) enriches every member; ids the roster
    // doesn't return (rare races) still yield a bare-id record.
    const roster = new Map<string, SlackUserRecord>();
    for (const raw of await readAllUsers({ client, limits: this.readLimits })) {
      const record = normalizeUser(raw as Record<string, unknown>);
      if (record) roster.set(record.id, record);
    }
    const results: RelatedResult[] = [];
    for (const id of memberIds) {
      const position = await this.userPosition(
        roster.get(id) ?? { id, name: null, real_name: null, email: null },
      );
      if (position) results.push(position);
    }
    return results;
  }

  /** `msg-[r:replies]->` — the thread under this message (replies only, the
   *  parent itself excluded). A message with no thread yields nothing. The
   *  listing side of `Replies` (the edge is listable and listenable): a plain
   *  `await` takes its first reply before waiting. A busy thread pages the
   *  same way `pageHistory` pages channel history. */
  private async messageReplies(position: SourcePosition): Promise<RelatedResult[]> {
    // The thread as a reply write and `awaitKeys` see it: a message written
    // here carries its channel as `channelId` and its bare ts as its id, one
    // read or delivered carries `channel`.
    const data = (positionData(position) ?? {}) as Record<string, unknown>;
    const externalId = positionRecordId(position) ?? (typeof data.ts === 'string' ? data.ts : undefined);
    if (externalId === undefined) return [];
    const { channelId, threadTs: rootTs } = replyAnchorFromParent({ externalId, data });
    if (!channelId || !rootTs) return [];
    const client = await this.requireSlackApiClient('getRelated(replies)');
    const resolver = await this.resolver();
    const naturalMessage = resolver.naturalTypeName(SLACK_MESSAGE_TYPE_ID);
    const messages = await this.pageReplies({ client, channelId, rootTs });
    return messages
      .filter((raw) => (raw as { ts?: string }).ts !== rootTs)
      .map((raw) => ({
        position: makeStablePosition({
          adapterType: this.adapterType,
          recordType: naturalMessage,
          recordId: `${channelId}:${(raw as { ts?: string }).ts ?? ''}`,
          data: { ...(raw as Record<string, unknown>), channel: channelId },
        }),
      }));
  }

  /** Every page of `conversations.replies`, following the cursor the way
   *  `pageHistory` follows it over channel history; a thread longer than
   *  `replies_pages` fails by name. */
  private async pageReplies(input: {
    client: { api: { conversations: { replies: SlackConversationsReplies } } };
    channelId: string;
    rootTs: string;
  }): Promise<unknown[]> {
    return readAllPages<unknown>({
      what: `the replies to ${input.rootTs} in channel ${input.channelId}`,
      setting: 'replies_pages',
      pages: this.readLimits.repliesPages,
      read: async (cursor) => {
        const page = await input.client.api.conversations.replies({
          channel: input.channelId,
          ts: input.rootTs,
          limit: REPLIES_PAGE_SIZE,
          ...(cursor !== undefined ? { cursor } : {}),
        });
        return { items: page.messages ?? [], next: page.response_metadata?.next_cursor };
      },
    });
  }

  /** `msg-[u:author]->` — the posting user, resolved via users.info. */
  private async messageAuthor(data: SlackMessageData): Promise<RelatedResult[]> {
    if (!data.user) return [];
    const client = await this.requireSlackApiClient('getRelated(author)');
    const info = await client.api.users.info({ user: data.user });
    const record = info.user
      ? normalizeUser(info.user as Record<string, unknown>)
      : { id: data.user, name: null, real_name: null, email: null };
    const position = await this.userPosition(record);
    return position ? [position] : [];
  }

  /**
   * `msg-[c:channel]->` — the up-hop to the Channel this message is in, so a
   * movement can post a fresh top-level message back to it. HONEST resolution:
   * we only yield a Channel node we can genuinely resolve — no `data.channel`,
   * no usable client, or a failed / channel-less `conversations.info` all yield
   * `[]` rather than fabricating a bare-id Channel. (The common post-back case
   * always resolves: the bot is a member of the channel it was mentioned in.)
   */
  private async messageChannel(data: SlackMessageData): Promise<RelatedResult[]> {
    const channelId = data.channel;
    if (!channelId) return [];
    const client = await this.getSlackApiClient();
    if (!client) return [];
    const resolver = await this.resolver();
    try {
      const info = await client.api.conversations.info({ channel: channelId });
      const record = info.channel
        ? normalizeChannel(info.channel as Record<string, unknown>)
        : null;
      if (!record) return [];
      return [
        {
          position: makeStablePosition({
            adapterType: this.adapterType,
            recordType: resolver.naturalTypeName(SLACK_CHANNEL_TYPE_ID),
            recordId: record.id,
            data: record,
          }),
        },
      ];
    } catch (err) {
      this.sources.log.warn('[SlackAdapter.getRelated] channel up-hop resolution failed', {
        teamId: this.sources.tenant,
        channelId,
        error: err instanceof Error ? err.message : String(err),
      });
      return [];
    }
  }

  // ── 4d. Arrivals — `await ch-[:Messages]->`, `await m-[:Interactions]->` …
  //
  // A channel's `Messages` are keyed by the channel's id. A message's three
  // listenable edges are keyed by a message, `channel:ts`, so neither key
  // can be taken for the other: its own for `Interactions` (a press names the
  // message it was on) and `Reactions` (a reaction names its message), its
  // thread root's for `Replies` (a reply names its thread). The key comes
  // from the head alone, through the same anchors a reaction and a reply
  // write use, so they agree on which message, and which thread, a message
  // is. What lands there arrives with the inbound delivery
  // (`preprocessInbound`'s `arrivals`, inbound.ts).
  readonly arrivals: ArrivalsCapability = {
    awaitKeys: async ({ edge, heads }: { edge: string; heads: AwaitHead[] }): Promise<AwaitKey[]> => {
      const listened = listenableEdgeOf(edge);
      if (listened === undefined) {
        throw new Error(
          `SlackAdapter.awaitKeys: '${edge}' is not a listenable edge (only '${SLACK_MESSAGES_EDGE_NAME}', '${SLACK_INTERACTIONS_EDGE_NAME}', '${SLACK_REACTIONS_EDGE_NAME}' and '${SLACK_REPLIES_EDGE_NAME}').`,
        );
      }
      const keyOf = (head: AwaitHead): string => {
        const parent = { externalId: head.recordId, data: head.headData };
        const messageKey = (channelId: string | undefined, ts: string): string => {
          if (channelId === undefined) {
            throw new Error(
              `SlackAdapter.awaitKeys: the message ${head.recordId} carries no channel (its data names neither \`channel\` nor \`channelId\`), so '${edge}' has no key to wait under.`,
            );
          }
          return slackMessageKey(channelId, ts);
        };
        switch (listened) {
          case SLACK_MESSAGES_EDGE_NAME:
            return head.recordId;
          case SLACK_INTERACTIONS_EDGE_NAME:
          case SLACK_REACTIONS_EDGE_NAME: {
            const { channelId, ts } = reactionAnchorFromParent(parent);
            return messageKey(channelId, ts);
          }
          case SLACK_REPLIES_EDGE_NAME: {
            const { channelId, threadTs } = replyAnchorFromParent(parent);
            return messageKey(channelId, threadTs);
          }
        }
      };
      return heads.map((head) => ({ key: keyOf(head) }));
    },
  };

  /**
   * Stamp the workspace's REAL channel names onto the Channel type's `Name`
   * field as OPEN knownValues, so a typo'd `WHERE \`Name\` == "genral"` warns at
   * author time with a did-you-mean (the lookup-miss safety net — §5.4). No
   * knownValuePattern: ids don't belong in a Name equality, so an id-shaped
   * literal warning is a feature. Best-effort: any failure returns the
   * static descriptor with the failure noted, never a false "no channels".
   *
   * The prose says HOW MANY and where to look; it does not list them. It used
   * to inline the first 50, sorted — which on a real workspace reads as the
   * authoritative list while stopping partway through the alphabet. An agent
   * grounding on it called every channel past the cut unknown (reported live
   * against `hjjs-action-items` and `test-inbound-slack`, both real, while the
   * complete list sat in `knownValues` beside it).
   *
   * The list was never truncated; the SECOND COPY of it was. Two renderings of
   * one fact, only one of them complete, is the same defect class as a schema
   * the editor and the compiler each computed their own way: whichever copy the
   * reader happens to trust decides the answer. So there is one list, and the
   * prose points at it instead of paraphrasing it.
   */
  private async withLiveChannelKnownValues(
    descriptor: SchemaTypeDescriptor,
  ): Promise<SchemaTypeDescriptor> {
    const nameField = descriptor.fields.find((f) => f.fieldId === 'name');
    if (!nameField) return descriptor;
    const withNote = (note: string): SchemaTypeDescriptor => ({
      ...descriptor,
      fields: descriptor.fields.map((f) =>
        f === nameField
          ? { ...f, description: `${f.description ?? ''} ${note}`.trim() }
          : f,
      ),
    });
    try {
      const client = await this.getSlackApiClient();
      if (!client) return descriptor;
      // A hint on a description the engine asks for often: a failing Slack is asked once, not once per description.
      const listed = await client.api.withFailureKept({ what: 'the channels offered as the Name field\'s values', ms: 5000 }, () => this.listConversationsResilient(client));
      const names = listed.channels
        .map((ch) => (ch as { name?: unknown }).name)
        .filter((n): n is string => typeof n === 'string' && n.length > 0)
        .sort();
      if (names.length === 0) return descriptor;
      const noted = withNote(
        `This workspace has ${names.length} ${names.length === 1 ? 'channel' : 'channels'} — ` +
          "every one of them is offered as a value for this field, so use the field's " +
          'own values rather than guessing or assuming a channel is missing.' +
          (listed.publicOnly
            ? ' (Public channels only — reconnect Slack to include private ones.)'
            : ''),
      );
      return {
        ...noted,
        fields: noted.fields.map((f) =>
          f.fieldId === 'name' ? { ...f, knownValues: names } : f,
        ),
      };
    } catch (err) {
      if (err instanceof SlackPageLimitError) return withNote(`Channel listing unavailable: ${err.message}`);
      const code =
        (err as { data?: { error?: string } } | undefined)?.data?.error ??
        (err instanceof Error && /\((\w+)\)/.test(err.message)
          ? /\((\w+)\)/.exec(err.message)![1]
          : 'error');
      return withNote(
        `Channel listing unavailable (${code}) — reconnect Slack if this persists.`,
      );
    }
  }

  /** The workspace's client, or null (the read paths that need one answer
   *  nothing without it). The one seam every Slack call goes through. */
  private async getSlackApiClient(): Promise<SlackAPIClient | null> {
    return this.sources.client();
  }

  /**
   * The `File` primitive for a Slack file record — a `FileRef` descriptor
   * naming this instance as the owner and the raw Slack file id as the handle,
   * redeemed through `resolveFileRef`. Returns null when the record carries no
   * file id.
   */
  private slackFileRef(record: SlackFileRecord | null): FileRef | null {
    if (!record?.id) return null;
    const id = record.id;
    const contentType = record.contentType ?? undefined;
    return {
      __brand: 'FileRef',
      name: record.name || undefined,
      contentType,
      size: record.size ?? undefined,
      source: ownedFileSource({
        adapterType: SLACK_ADAPTER_TYPE,
        ...(this.sources.credentialRef !== undefined ? { credentialsId: this.sources.credentialRef } : {}),
        handle: id,
      }),
    };
  }

  // ── 4c. Byte resolution (owner-side) ─────────────────────────────────────
  // Slack OWNS the FILE resources it emits (P4): the host redeems their
  // handle here, on the instance the descriptor names. The handle is the raw
  // Slack file id; Slack file bytes live behind an authenticated
  // `url_private_download`, so the id is resolved to that URL via `files.info`
  // and fetched WITH the bot token — the owner's own creds, as P4 requires.
  // The answer is the link's body and the size and type `files.info` states;
  // the kit stores it through the host, so nothing here holds the file.
  //
  // owners serve bytes
  /** The module's `resolveFileRef` (see `slack_module.ts`). A fresh round trip each call. */
  async download(input: { ref: FileRef }): Promise<SlackDownload> {
    const handle = fileHandle(input.ref);
    if (!handle) {
      throw new Error(
        `${SLACK_ADAPTER_TYPE}.resolveFileRef: FileRef has no source handle to resolve.`,
      );
    }
    const client = await this.getSlackApiClient();
    if (!client) throw new Error(this.sources.missingClient('streamSlackFileBytes'));
    return downloadSlackFile({
      client,
      fetch: this.sources.fetch,
      log: this.sources.log,
      handle,
      ...(input.ref.contentType !== undefined ? { fallbackContentType: input.ref.contentType } : {}),
    });
  }

  // ── 5. Writes — target side (edge-anchored posts / replies) ───────────
  // `writeResource` stays undefined: Slack's outbound API doesn't model
  // "attach this set of facts + per-property evidence to an existing
  // message". A Slack Message is created ONLY along an edge — post via a
  // Channel's `Messages`, reply via a message's `Replies` — and the channel
  // + thread come from the parent, never from fields. Overriding
  // `createRecord` here (vs inheriting BaseAdapter's notWriteCapable() throw)
  // is how the framework promotes a source-only adapter to source+target —
  // the method-presence signal the editor's target picker reads.

  async createRecord(input: WriteInput): Promise<WriteResult> {
    const client = await this.requireSlackApiClient('createRecord');
    // Natural currency in: recordType is the written type's displayName,
    // field keys are field displayNames — resolve to internal ids first.
    const resolver = await this.resolver({ types: [input.recordType] });
    const fields = Object.fromEntries(
      Object.entries(input.fields).map(([key, value]) => [
        resolver.fieldId(naturalName(input.recordType), naturalName(key)),
        value,
      ]),
    );
    const parent = singleParentLink(input);
    if (!parent) {
      throw new Error(
        'SlackAdapter.createRecord: a Slack write is created along an edge — ' +
          'post via a Channel (`ch-[:Messages]->`), reply via a message ' +
          '(`msg-[:Replies]->`), or react to one (`msg-[:Reactions]->`). ' +
          'There is no top-level create.',
      );
    }
    const parentTypeId = await this.resolveTypeRef(parent.recordType);
    const edge = naturalName(parent.edgeName);
    if (parentTypeId === SLACK_MESSAGE_TYPE_ID && edge === SLACK_MESSAGE_THREAD_EDGE_NAMES.reactions) {
      const { channelId, ts } = reactionAnchorFromParent(parent);
      if (!channelId) throw new Error(NO_PARENT_CHANNEL('reaction'));
      return addReaction({ client, log: this.sources.log, anchor: { channelId, ts }, fields });
    }
    return createUnifiedMessage({
      client,
      host: this.sources,
      anchor: this.messageWriteAnchor({ parent, parentTypeId, edge }),
      fields,
    });
  }

  /** Dispatch is keyed on the ANCHOR — (parent type, edge) — never on a
   *  sentinel recordType. Parent Channel → post; parent Slack Message →
   *  reply (thread + channel derived from the parent's identity/data). */
  private messageWriteAnchor(input: {
    parent: ParentLink;
    parentTypeId: string;
    edge: string;
  }): SlackWriteAnchor {
    const { parent, parentTypeId, edge } = input;
    if (parentTypeId === SLACK_CHANNEL_TYPE_ID && edge === SLACK_CHANNEL_EDGE_NAMES.messages) {
      return { kind: 'post', channelId: parent.externalId };
    }
    if (parentTypeId === SLACK_MESSAGE_TYPE_ID && edge === SLACK_MESSAGE_THREAD_EDGE_NAMES.replies) {
      const { channelId, threadTs } = replyAnchorFromParent(parent);
      if (!channelId) throw new Error(NO_PARENT_CHANNEL('reply'));
      return { kind: 'reply', channelId, threadTs };
    }
    throw new Error(
      `SlackAdapter.createRecord: a Slack Message cannot be created along '${parent.recordType}'-[:${parent.edgeName}]->.`,
    );
  }

  /**
   * SLACK_MESSAGE — the field function advertised on the message `text`
   * fields. Composes a Slack-formatted message (roster-free; `@[Name]`
   * mention tokens are resolved at the write boundary). No Slack client
   * needed — composition is a pure LLM call.
   *
   */
  async invokeFieldFunction(input: InvokeFieldFunctionInput): Promise<unknown> {
    if (input.functionName.toUpperCase() === SLACK_MESSAGE_FUNCTION.name) {
      return this.sources.compose(input.args as { instructions: string; data: unknown[] });
    }
    throw new Error(
      `SlackAdapter.invokeFieldFunction: unknown function "${input.functionName}" ` +
        `on "${input.recordType}.${input.fieldId}".`,
    );
  }

  /**
   * Slack messages can technically be edited via `chat.update`, but this
   * adapter only ever posts — so an update fails loudly rather than
   * inventing an edit surface the write side never had.
   */
  async updateRecord(_input: UpdateInput): Promise<UpdateResult> {
    throw new Error(
      'SlackAdapter.updateRecord: Slack messages are not updatable through this adapter.',
    );
  }

  /** Slack messages can be deleted via `chat.delete`, but — as with
   *  update — this adapter only ever posts, so deletion is unsupported. */
  async deleteRecord(_input: DeleteInput): Promise<DeleteResult> {
    throw new Error(
      'SlackAdapter.deleteRecord: Slack messages are not deletable through this adapter.',
    );
  }

  /**
   * Like `getSlackApiClient`, but throws on a missing / malformed
   * credential. The actor-email read path is failure-resilient (returns
   * null), but a write with no usable Slack client is a hard
   * misconfiguration — fail loudly so the engine surfaces it rather than
   * silently dropping the post.
   */
  private async requireSlackApiClient(
    op: string,
  ): Promise<SlackAPIClient> {
    const client = await this.getSlackApiClient();
    if (!client) throw new Error(this.sources.missingClient(op));
    return client;
  }
}

/**
 * Normalise a raw Slack file ref (the shape Slack delivers on
 * `event.files[]`) into the adapter's descriptor-aligned record shape.
 * Single conversion point so the FILE Resource builder and the
 * `getRelated('files', …)` fan-out always emit consistent field names.
 */
function normalizeSlackFileRef(file: SlackFileRef): SlackFileRecord {
  const url = file.url_private_download ?? file.url_private ?? null;
  const name = file.name ?? file.title ?? file.id ?? '';
  return {
    id: file.id ?? '',
    name,
    contentType: file.mimetype ?? null,
    url,
    size: file.size ?? null,
    data: null,
  };
}

/**
 * Field reads for slack:file positions. Field ids match the descriptor
 * (`id` / `name` / `contentType` / `url` / `size` / `data`). Unknown
 * ids return null so authors who walk a non-published field get the
 * scalar `null` (matching the message-scalar default), not an exception.
 */
function readSlackFileField(record: SlackFileRecord | null, fieldId: string): unknown {
  if (!record) return null;
  switch (fieldId) {
    case 'id': return record.id || null;
    case 'name': return record.name || null;
    case 'contentType': return record.contentType ?? null;
    case 'url': return record.url ?? null;
    case 'size': return record.size ?? null;
    case 'data': return record.data ?? null;
    default: return null;
  }
}

/**
 * Heuristic: a `webhook-event` position whose `data` carries the
 * normalised file shape (id + name + contentType/url/size/data slots)
 * is a slack:file traversal target, not the inbound Slack event itself.
 * Inbound Slack events don't carry an `id` field on the inner event
 * object (they have `ts` / `event_ts`), so the `id`-typed key is the
 * disambiguator. Field-name diff (`contentType` vs `text`) provides a
 * second-level safety check against ambiguity.
 */
function isSlackFileRecord(data: unknown): data is SlackFileRecord {
  if (!data || typeof data !== 'object') return false;
  const obj = data as Record<string, unknown>;
  return typeof obj.id === 'string' && 'contentType' in obj && 'url' in obj;
}
