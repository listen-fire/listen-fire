// Slack adapter — target/write side (message-write-unification chunk 1).
// ONE message type (`slack:message`), readable and writable, created only
// along edges:
//
//   Channel -[:Messages]->  Slack Message    — a top-level post
//   msg     -[:Replies]->   Slack Message    — a thread reply
//   msg     -[:Reactions]-> Slack Reaction   — an emoji reaction
//
// `channel` is never a field and `thread_ts` is never exposed: parentage
// supplies both (the parent link's externalId + data — §5.2 of the design).
// A `File` value on the write takes the upload flow with the Message text
// riding as the file's `initial_comment` — one visible Slack message either
// way (verified against the Slack API docs, design resolution 6).

import type { ModuleLog } from 'module-kit/define';
import type { StreamingFetch } from 'module-kit/request_body';
import { WriteNotAppliedError } from 'module-kit/write_outcome';
import { postUpload, uploadAddress } from './file_bodies';
import { SlackApiError, type SlackAPIClient } from './api_client';
import type { FileRef, WriteResult } from 'movement-engine/public/adapter';

import { SLACK_ADAPTER_TYPE } from './types';
import { finalizeMessageText } from './mentions';
import { DEFAULT_SLACK_READ_LIMITS, type SlackReadLimits } from './paged_reads';
import { SLACK_MAX_TOPIC_LENGTH, SLACK_TOPIC_BLOCK_PREFIX, slackMessageKey, slackTopicBlockId } from './inbound';

type SlackClient = SlackAPIClient;

/** Where a message write lands — derived from the parent link, never fields. */
export type SlackWriteAnchor =
  | { kind: 'post'; channelId: string }
  | { kind: 'reply'; channelId: string; threadTs: string };

/** Where a reaction lands — the parent message's own channel + ts. */
export type SlackReactionAnchor = { channelId: string; ts: string };

/** A parent Slack Message as the write path sees it — the shape both anchors
 *  are derived from. */
interface SlackWriteParent {
  externalId: string;
  data?: Record<string, unknown>;
}

function str(v: unknown): string | undefined {
  return typeof v === 'string' && v.length > 0 ? v : undefined;
}

/**
 * A parent message's OWN channel + ts, however its identity was minted. Read
 * positions key `recordId = "<channelId>:<ts>"` (index.ts channel
 * history/replies) while an inbound event's stable id and a WriteResult
 * externalId are the bare ts — in the bare case the channel rides the parent's
 * data (`channel` on positions/events, `channelId` on WriteResult data).
 */
function parentMessageIdentity(parent: SlackWriteParent): {
  channelId: string | undefined;
  ts: string;
} {
  const composite = /^([CDG][A-Z0-9]+):(.+)$/.exec(parent.externalId);
  const data = parent.data ?? {};
  return {
    channelId: composite ? composite[1] : str(data.channel) ?? str(data.channelId),
    ts: composite ? composite[2] : parent.externalId,
  };
}

/**
 * Split a parent Slack Message's identity into channel + thread anchor.
 * A reply-to-a-reply anchors the thread ROOT: the parent's own `thread_ts` /
 * `threadTs` wins over its ts.
 */
export function replyAnchorFromParent(
  parent: SlackWriteParent,
): { channelId: string | undefined; threadTs: string } {
  const { channelId, ts } = parentMessageIdentity(parent);
  const data = parent.data ?? {};
  return { channelId, threadTs: str(data.thread_ts) ?? str(data.threadTs) ?? ts };
}

/**
 * The same split for a reaction — and it stops at the parent's OWN ts rather
 * than climbing to the thread root the way a reply does. A reply JOINS a
 * thread; a reaction sticks to the one message it was handed, which for a
 * message that is itself a thread reply is not the root.
 */
export function reactionAnchorFromParent(
  parent: SlackWriteParent,
): { channelId: string | undefined; ts: string } {
  return parentMessageIdentity(parent);
}

async function ensureChannelMembership({ client, channelId, unsent }: { client: SlackClient; channelId: string; unsent: string }): Promise<void> {
  const info = await client.api.conversations.info({ channel: channelId });
  if (!info.channel?.is_member) {
    // Joining is a write, but what is being written is the message that comes after it: a join that fails leaves that unsent.
    await client.api.conversations.join({ channel: channelId }).catch((cause: unknown) => {
      throw new WriteNotAppliedError(`SlackAdapter: could not join channel ${channelId}, so ${unsent}: ${cause instanceof Error ? cause.message : String(cause)}`, { cause });
    });
  }
}

/** The writeUnion clash wording, mirrored from the checker's
 *  `WRITE_UNION_UNSATISFIED` message (slack/index.ts's `writeUnion` variant
 *  names + field display names) — defense in depth: runtime never trusts
 *  that a payload came through the checker. */
const WRITE_UNION_CLASH =
  "SlackAdapter.createRecord: a Slack Message is either a file post (Message, File) or an interactive post (Message, Blocks) — File and Blocks can't both be set.";

/** Buttons are the interactive post written as fields: Slack's Block Kit
 *  holds them, so a write cannot also set the blocks or the file. */
const BUTTONS_CLASH = "SlackAdapter.createRecord: a Slack Message's Buttons can't be combined with Blocks or File";

/** A Topic is stored as the id of the block a message's buttons sit in, so
 *  a message without Buttons has nowhere to hold one. The checker's write
 *  union keeps it off a file post and a Blocks post; this keeps it off a
 *  plain one, which the union cannot tell apart from a post with buttons
 *  not yet written. */
export const TOPIC_WITHOUT_BUTTONS =
  "SlackAdapter.createRecord: a Slack Message's Topic needs Buttons: Slack keeps it as the id of the block the buttons sit in (`lf:<topic>`), so a press carries it back; a message without Buttons has nowhere to hold one.";

/** The block ids a Topic is kept on (`lf:<topic>`) are the module's: a
 *  message's own Blocks using one would read back as a Topic no write set. */
export function reservedBlockId(blockId: string): string {
  return `SlackAdapter.createRecord: a Slack Message's Blocks use the block id '${blockId}', and block ids starting '${SLACK_TOPIC_BLOCK_PREFIX}' are reserved for a Topic (kept on the block its Buttons sit in): give the block another id.`;
}

/**
 * The one create path: post or reply, decided by the anchor; text and/or
 * file and/or blocks, decided by the fields (internal currency: `text` /
 * `file` / `blocks` — the adapter's createRecord resolves natural names
 * before calling this). At least one of Message / File / Blocks is
 * required, and File + Blocks is a loud clash — the same union the checker
 * enforces at save time (`writeUnion` on the descriptor), enforced again
 * here because the type system can't say either-of and runtime never
 * trusts that a payload came through the checker.
 */
/** What a write reaches beyond Slack: where it logs, the fetch an upload
 *  posts its bytes with, and the stored files a write is handed (a file
 *  another system owns, stored by the host before the write is sent). */
export interface SlackWriteHost {
  log: ModuleLog;
  /** How many pages a roster read takes; the defaults when absent. */
  readLimits?: SlackReadLimits;
  fetch: StreamingFetch;
  files: {
    /** The bytes of a stored file, opened again by each call. */
    read(file: FileRef): AsyncIterable<Uint8Array>;
  };
}

export async function createUnifiedMessage(input: {
  client: SlackClient;
  host: SlackWriteHost;
  anchor: SlackWriteAnchor;
  fields: Record<string, unknown>;
}): Promise<WriteResult> {
  const { client, host, anchor, fields } = input;
  const text = str(fields.text);
  const fileValue = asFileValue(fields.file);
  const blocks = asBlocksValue(fields.blocks);
  const buttons = asButtonsValue(fields.buttons);
  const topic = asTopicValue(fields.topic);
  if (topic !== undefined && buttons === undefined) {
    throw new Error(TOPIC_WITHOUT_BUTTONS);
  }
  if (!text && !fileValue && blocks === undefined && buttons === undefined) {
    throw new Error(
      'SlackAdapter.createRecord: a Slack Message needs at least one of Message / File / Blocks.',
    );
  }
  if (buttons !== undefined && (fileValue || blocks !== undefined)) {
    throw new Error(BUTTONS_CLASH);
  }
  if (buttons !== undefined && !text) {
    throw new Error(
      'SlackAdapter.createRecord: a Slack Message with Buttons needs its Message text: the buttons sit under it, and a notification shows it.',
    );
  }
  if (fileValue && blocks !== undefined) {
    throw new Error(WRITE_UNION_CLASH);
  }
  // A file with no length cannot be declared to Slack: refused before any request.
  const upload = fileValue ? uploadOf(fileValue, host) : undefined;
  const reserved = blocks
    ?.map((block): unknown => (typeof block === 'object' && block !== null ? Reflect.get(block, 'block_id') : undefined))
    .find((id): id is string => typeof id === 'string' && id.startsWith(SLACK_TOPIC_BLOCK_PREFIX));
  if (reserved !== undefined) {
    throw new Error(reservedBlockId(reserved));
  }
  const channelId = anchor.channelId;
  await ensureChannelMembership({ client, channelId, unsent: 'nothing was posted' });
  // Resolve @[Name] mention tokens against the channel roster + mrkdwn
  // safety net — the channel is known here. Blocks are NOT touched: verbatim
  // means verbatim, and mention/mrkdwn finalisation is a Message-text concern.
  const finalText = text ? await finalizeMessageText({ client, channelId, text, log: host.log, limits: host.readLimits ?? DEFAULT_SLACK_READ_LIMITS }) : undefined;
  const threadTs = anchor.kind === 'reply' ? anchor.threadTs : undefined;

  if (upload) {
    // A file share carries no interactive blocks (Slack's upload flow has no
    // blocks surface) — the writeUnion rules this combination out already.
    return uploadFileMessage({ client, host, channelId, threadTs, upload, comment: finalText });
  }

  // Blocks ride verbatim; `text` is the notification fallback Slack shows in
  // previews/notifications, omitted entirely when absent (Slack accepts a
  // blocks-only post).
  const posted = buttons !== undefined && finalText !== undefined ? buttonBlocks(finalText, buttons, topic) : blocks;
  const response = await postMessage({ client, channelId, threadTs, text: finalText, blocks: posted });
  if (!response.ts) {
    throw new Error('SlackAdapter.createRecord: Slack returned no message ts.');
  }
  return {
    adapterType: SLACK_ADAPTER_TYPE,
    // The message's record id, `channel:ts`: the name it has when its
    // channel is listed and when it arrives, so the host knows a message
    // that arrives as the one a run wrote.
    externalId: slackMessageKey(channelId, response.ts),
    data: {
      channelId,
      ts: response.ts,
      ...(threadTs !== undefined ? { threadTs } : {}),
      // What the message holds, as a listed one does: its `Topic` is read
      // from its blocks.
      ...(posted !== undefined ? { blocks: posted } : {}),
      name: finalText,
      url: channelPermalink(channelId, response.ts),
    },
  };
}

/**
 * The reaction write: `reactions.add` on the message the write anchored off.
 * Channel and ts come from that parent — nothing about WHICH message a
 * reaction lands on is ever a field, exactly as with a reply's thread.
 *
 * `already_reacted` is Slack reporting that the reaction the write asked for is
 * already there, which is the state the author wanted: a no-op success, so
 * re-running a movement over the same message is idempotent like every other
 * write on this adapter.
 */
export async function addReaction(input: {
  client: SlackClient;
  log: ModuleLog;
  anchor: SlackReactionAnchor;
  fields: Record<string, unknown>;
}): Promise<WriteResult> {
  const { client, anchor, fields } = input;
  const emoji = emojiName(fields.emoji);
  if (!emoji) {
    throw new Error(
      'SlackAdapter.createRecord(reaction): the "Emoji" field must carry an emoji ' +
        'name — e.g. "thumbsup".',
    );
  }
  await ensureChannelMembership({ client, channelId: anchor.channelId, unsent: 'no reaction was added' });
  try {
    await client.api.reactions.add({
      channel: anchor.channelId,
      timestamp: anchor.ts,
      name: emoji,
    });
  } catch (err) {
    if (slackErrorCode(err) !== 'already_reacted') throw err;
    input.log.info(
      `[SlackAdapter.write] :${emoji}: was already on ${anchor.channelId}/${anchor.ts}`,
    );
  }
  return {
    adapterType: SLACK_ADAPTER_TYPE,
    // Deterministic, so a re-run of the same movement over the same message
    // mints the same handle — matching the idempotent write behind it.
    externalId: `reaction:${anchor.channelId}:${anchor.ts}:${emoji}`,
    // Shaped like an inbound `reaction_added` payload so the Reaction's own
    // `Message` / `Channel` edges resolve off this handle. `user` is absent on
    // purpose: the reactor is the bot, and inventing a member id would be a lie.
    data: {
      reaction: emoji,
      item: { type: 'message', channel: anchor.channelId, ts: anchor.ts },
    },
  };
}

/**
 * The bare emoji name Slack's API wants. Authors write the name they see in
 * Slack, which is as often `:eyes:` as `eyes` — the surrounding colons are
 * Slack's own display convention for the very same value, so stripping them is
 * normalising one spelling, not guessing at intent.
 */
function emojiName(raw: unknown): string | undefined {
  if (typeof raw !== 'string') return undefined;
  const name = raw.trim().replace(/^:|:$/g, '');
  return name.length > 0 ? name : undefined;
}

/** Slack's own error code off a refusal by Slack. */
function slackErrorCode(err: unknown): string | undefined {
  return err instanceof SlackApiError ? err.data?.error : undefined;
}

/**
 * `chat.postMessage`, enriched on failure: Slack's `invalid_blocks`-class
 * errors carry the specific complaint in `response_metadata.messages` —
 * this is the agreed cost of verbatim, check-time-untyped blocks: no static
 * guarantee, but a loud, specific run error instead of a silent post.
 */
async function postMessage(input: {
  client: SlackClient;
  channelId: string;
  threadTs: string | undefined;
  text: string | undefined;
  blocks: unknown[] | undefined;
}): Promise<{ ts?: string }> {
  const { client, channelId, threadTs, text, blocks } = input;
  const thread = threadTs !== undefined ? { thread_ts: threadTs } : {};
  try {
    if (blocks !== undefined) {
      return await client.api.chat.postMessage({
        channel: channelId,
        ...thread,
        ...(text !== undefined ? { text } : {}),
        blocks,
        unfurl_links: false,
        unfurl_media: false,
      });
    }
    if (text === undefined) {
      // Unreachable given `createUnifiedMessage`'s at-least-one precondition;
      // kept so this function is honest on its own rather than trusting the
      // caller silently.
      throw new Error('SlackAdapter.createRecord: a Slack Message post needs Message text when there are no Blocks.');
    }
    return await client.api.chat.postMessage({
      channel: channelId,
      ...thread,
      text,
      unfurl_links: false,
      unfurl_media: false,
    });
  } catch (err) {
    throw enrichPostMessageError(err);
  }
}

function enrichPostMessageError(err: unknown): Error {
  const data = err instanceof SlackApiError ? err.data : undefined;
  const messages = data?.response_metadata?.messages;
  if (!Array.isArray(messages) || messages.length === 0) {
    return err instanceof Error ? err : new Error(String(err));
  }
  return new Error(
    `SlackAdapter.createRecord: Slack rejected the post${data?.error ? ` (${data.error})` : ''} — ${messages.join('; ')}`,
    { cause: err },
  );
}

/**
 * The upload flow (files.getUploadURLExternal → POST bytes →
 * files.completeUploadExternal). A Slack file share IS its own message —
 * the Message text rides as `initial_comment` so text+file is ONE visible
 * message (design resolution 6). Slack returns no share-message ts
 * synchronously, so the file id is the write's externalId; `channelId`
 * (+ `threadTs`) still ride the handle data for downstream anchoring.
 *
 * Nothing is in the channel until the third call, so a failure of the first
 * two was not applied, whatever Slack said; the third follows the write rule.
 */
async function uploadFileMessage(input: {
  client: SlackClient;
  host: SlackWriteHost;
  channelId: string;
  threadTs: string | undefined;
  upload: FileUpload;
  comment: string | undefined;
}): Promise<WriteResult> {
  const { client, host, channelId, threadTs, upload, comment } = input;
  const { fileName } = upload;
  const given = await client.api.files.getUploadURLExternal({ filename: fileName, length: upload.length }).catch((cause: unknown) => {
    throw new WriteNotAppliedError(`SlackAdapter.createRecord: Slack did not give an upload address for "${fileName}" (${cause instanceof Error ? cause.message : String(cause)}); nothing was posted to the channel`, { cause });
  });
  if (!given.upload_url || !given.file_id) {
    throw new WriteNotAppliedError(`SlackAdapter.createRecord: Slack did not give an upload address for "${fileName}" (${given.error ?? 'its answer named no address'}); nothing was posted to the channel`);
  }
  const address = uploadAddress(given.upload_url, { apiOrigin: client.api.origin, fileName });
  await postUpload({ fetch: host.fetch, log: host.log, address, source: upload.source, length: upload.length, contentType: upload.contentType, fileName, token: client.api.token });
  await client.api.files.completeUploadExternal({
    channel_id: channelId,
    ...(threadTs !== undefined ? { thread_ts: threadTs } : {}),
    ...(comment !== undefined ? { initial_comment: comment } : {}),
    files: [{ id: given.file_id, title: fileName }],
  });
  host.log.info(`[SlackAdapter.write] uploaded "${fileName}" to ${channelId}`);
  return {
    adapterType: SLACK_ADAPTER_TYPE,
    externalId: given.file_id,
    data: {
      channelId,
      fileId: given.file_id,
      ...(threadTs !== undefined ? { threadTs } : {}),
      name: comment ?? fileName,
    },
  };
}

/**
 * Slack archive permalink (archive-relative — a full permalink would need a
 * chat.getPermalink round-trip).
 */
function channelPermalink(channelId: string, ts: string): string {
  return `slack://archives/${channelId}/p${ts.replace('.', '')}`;
}

// ── Blocks (verbatim Block Kit passthrough) ─────────────────────────────────

/**
 * The only validation Blocks gets: it must be a LIST of block objects — no
 * per-key Block Kit typing (that is the deliberate cost of verbatim
 * passthrough; a malformed key surfaces as Slack's own `invalid_blocks` error,
 * see `enrichPostMessageError`). `undefined`/`null` and an empty list both mean
 * "no Blocks" (mirrors `file`'s falsy-is-absent treatment) so `Blocks: []`
 * behaves like the field was never set rather than posting an empty `blocks`
 * array.
 */
function asBlocksValue(raw: unknown): unknown[] | undefined {
  if (raw === undefined || raw === null) return undefined;
  if (!Array.isArray(raw)) {
    throw new Error(
      `SlackAdapter.createRecord: Blocks must be a LIST of Block Kit block objects, got ${describeBlocksValue(raw)}.`,
    );
  }
  for (const block of raw) {
    if (!block || typeof block !== 'object' || Array.isArray(block)) {
      throw new Error(
        `SlackAdapter.createRecord: Blocks must be a LIST of Block Kit block objects — found ${describeBlocksValue(block)} in the list.`,
      );
    }
  }
  return raw.length > 0 ? raw : undefined;
}

// ── Buttons ─────────────────────────────────────────────────────────────────

/** One button a message is written with: the label shown, and the value a
 *  press answers with (an `Interaction`'s `Actions` `Value`). */
export interface SlackButton {
  Text: string;
  Value: string;
}

// Slack's own limits on what a message with buttons posts (Block Kit's
// actions block, button element and section block). Checked here so a write
// past one fails naming the field, not with Slack's `invalid_blocks`.
const MAX_BUTTONS = 25;
const MAX_BUTTON_TEXT = 75;
const MAX_BUTTON_VALUE = 2000;
const MAX_SECTION_TEXT = 3000;

/**
 * The buttons a write gives, each `{ Text, Value }` with both text. Absent,
 * null and an empty list mean "no buttons", as for Blocks.
 */
function asButtonsValue(raw: unknown): SlackButton[] | undefined {
  if (raw === undefined || raw === null) return undefined;
  if (!Array.isArray(raw)) {
    throw new Error(`SlackAdapter.createRecord: Buttons must be a LIST of { Text, Value }, got ${describeBlocksValue(raw)}.`);
  }
  if (raw.length > MAX_BUTTONS) {
    throw new Error(`SlackAdapter.createRecord: a Slack Message holds at most ${MAX_BUTTONS} Buttons; this write has ${raw.length}.`);
  }
  const buttons = raw.map(buttonOf);
  return buttons.length > 0 ? buttons : undefined;
}

function buttonOf(entry: unknown, i: number): SlackButton {
  if (typeof entry !== 'object' || entry === null || Array.isArray(entry)) {
    throw new Error(`SlackAdapter.createRecord: Buttons[${i}] must be { Text, Value }, got ${describeBlocksValue(entry)}.`);
  }
  const text = buttonField(entry, i, 'Text', 'the label it shows');
  const value = buttonField(entry, i, 'Value', 'the value a press answers with');
  if (text.length > MAX_BUTTON_TEXT) {
    throw new Error(`SlackAdapter.createRecord: Buttons[${i}].Text is ${text.length} characters; Slack shows at most ${MAX_BUTTON_TEXT} on a button.`);
  }
  if (value.length > MAX_BUTTON_VALUE) {
    throw new Error(`SlackAdapter.createRecord: Buttons[${i}].Value is ${value.length} characters; Slack carries at most ${MAX_BUTTON_VALUE} in a button's value.`);
  }
  return { Text: text, Value: value };
}

function buttonField(button: object, i: number, field: 'Text' | 'Value', meaning: string): string {
  const value: unknown = field in button ? Reflect.get(button, field) : undefined;
  if (value === undefined || value === null || value === '') {
    throw new Error(`SlackAdapter.createRecord: Buttons[${i}] has no ${field}: each button needs ${meaning}.`);
  }
  if (typeof value !== 'string') {
    throw new Error(`SlackAdapter.createRecord: Buttons[${i}].${field} must be text, got ${describeBlocksValue(value)}.`);
  }
  return value;
}

/** A write's Topic: text Slack can hold as a block id. Absent and null mean
 *  none. */
function asTopicValue(raw: unknown): string | undefined {
  if (raw === undefined || raw === null) return undefined;
  if (typeof raw !== 'string' || raw.length === 0) {
    throw new Error(`SlackAdapter.createRecord: Topic must be text, got ${describeBlocksValue(raw)}.`);
  }
  if (raw.length > SLACK_MAX_TOPIC_LENGTH) {
    throw new Error(`SlackAdapter.createRecord: Topic is ${raw.length} characters; Slack holds at most ${SLACK_MAX_TOPIC_LENGTH} (it is kept as a block id).`);
  }
  return raw;
}

/**
 * The blocks a message with buttons posts: its text as a section, then one
 * actions block, whose id is the message's Topic when it has one. Each
 * button's `action_id` is its place (`lf_button_<i>`), since Slack needs one
 * distinct per block; what a press means is its value.
 */
export function buttonBlocks(text: string, buttons: readonly SlackButton[], topic?: string): unknown[] {
  if (text.length > MAX_SECTION_TEXT) {
    throw new Error(
      `SlackAdapter.createRecord: a Slack Message with Buttons has at most ${MAX_SECTION_TEXT} characters of Message text (Slack's limit for the text above the buttons); this one has ${text.length}.`,
    );
  }
  return [
    { type: 'section', text: { type: 'mrkdwn', text } },
    {
      type: 'actions',
      ...(topic !== undefined ? { block_id: slackTopicBlockId(topic) } : {}),
      elements: buttons.map((button, i) => ({
        type: 'button',
        text: { type: 'plain_text', text: button.Text },
        value: button.Value,
        action_id: `lf_button_${i}`,
      })),
    },
  ];
}

function describeBlocksValue(raw: unknown): string {
  if (typeof raw === 'string') return `the string "${raw}"`;
  if (raw === null) return 'null';
  if (Array.isArray(raw)) return 'an array';
  return `a ${typeof raw}`;
}

// ── File value handling (unchanged from the sentinel implementation) ──────

interface FileValue extends FileRef {
  content?: string;
}

function asFileValue(raw: unknown): FileValue | null {
  if (!raw || typeof raw !== 'object') return null;
  return raw as FileValue;
}

/** A file to upload: its exact length, which Slack is told before the first byte, and a source that opens its bytes again for each attempt. */
interface FileUpload {
  fileName: string;
  length: number;
  contentType: string;
  source: () => AsyncIterable<Uint8Array> | Uint8Array;
}

function uploadOf(fileValue: FileValue, host: SlackWriteHost): FileUpload {
  const fileName = fileValue.name ?? 'file';
  if (typeof fileValue.content === 'string') {
    const bytes = new TextEncoder().encode(fileValue.content);
    return { fileName, length: bytes.length, contentType: fileValue.contentType ?? 'text/plain', source: () => bytes };
  }
  const { size } = fileValue;
  if (size === undefined || !Number.isSafeInteger(size) || size < 0) {
    throw new WriteNotAppliedError(
      `SlackAdapter.createRecord: file value "${fileName}" carries no length, and Slack takes a file in one upload that declares its length. ` +
        'A file made from a web address has no length and cannot be attached: pass a file that came from a module or was stored instead.',
    );
  }
  if (fileValue.source === undefined) {
    throw new WriteNotAppliedError(`SlackAdapter.createRecord: could not retrieve file bytes for the File value "${fileName}": it names no stored file.`);
  }
  return { fileName, length: size, contentType: fileValue.contentType ?? 'application/octet-stream', source: () => host.files.read(fileValue) };
}

