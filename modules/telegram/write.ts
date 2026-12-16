// Telegram adapter — target/write side (message-write-unification chunk 3).
// ONE message type (`telegram:message`), readable and writable, created only
// along edges:
//
//   tg  -[:Messages]-> Telegram Message  — a direct message to the chat id
//                                           the write names (`Chat Id`)
//   msg -[:Replies]->  Telegram Message  — a threaded reply
//
// A DM names its chat in the `Chat Id` field. A reply never does, and
// `reply_to_message_id` is never exposed: the message replied to supplies
// both (the parent link's externalId + data — design §5.2).

import { z } from 'zod';

import type { WriteResult } from 'movement-engine/public/adapter';
import type { ModuleLog } from 'module-kit/define';
import { RetriesExhaustedError, declaredRequests, isRead, retryingFetch } from 'module-kit/retry_fetch';
import { WriteMayHaveAppliedError, WriteNotAppliedError } from 'module-kit/write_outcome';

import packageJson from './package.json';
import { TELEGRAM_ADAPTER_TYPE } from './types';

// ── Base-URL-aware Bot API client ───────────────────────────────────────────
// The real base is `https://api.telegram.org/bot<token>`; under the dev loop
// the adapter swaps in the fake-channels base (`injectFakeBaseUrl(creds,
// 'TELEGRAM')` sets `creds.baseUrl` to `${FAKE_CHANNELS_URL}/telegram`). The
// client takes the resolved base + bot token and issues `<base>/bot<token>/
// <METHOD>` calls — so implementer 2 can point it at the fake by setting the
// baseUrl, exactly like Slack's `slackApiUrl`.

export const TELEGRAM_REAL_BASE_URL = 'https://api.telegram.org';

const telegramEnvelope = z.object({
  ok: z.boolean(),
  result: z.unknown().optional(),
  error_code: z.number().optional(),
  description: z.string().optional(),
});

/** What Telegram's 429 body says to wait: `parameters.retry_after`, in seconds. */
const retryAfterBody = z.object({ parameters: z.object({ retry_after: z.number() }) });

const sentMessageSchema = z.object({
  message_id: z.number(),
  chat: z.object({ id: z.number() }).optional(),
  date: z.number().optional(),
  text: z.string().optional(),
});

const fileSchema = z.object({
  file_id: z.string(),
  file_unique_id: z.string(),
  file_size: z.number().optional(),
  file_path: z.string().optional(),
});

const requested = declaredRequests(packageJson);

export interface TelegramSentMessage {
  message_id: number;
  chat?: { id: number };
  date?: number;
  text?: string;
}

export interface TelegramFile {
  file_id: string;
  file_unique_id: string;
  file_size?: number;
  file_path?: string;
}

export interface SendMessageArgs {
  chat_id: string;
  text: string;
  reply_to_message_id?: number;
  /** Telegram's own `reply_markup`, verbatim — an inline keyboard, a reply
   *  keyboard, whatever the author assembled. Never inspected here. */
  reply_markup?: unknown;
}

export interface AnswerCallbackQueryArgs {
  callback_query_id: string;
  /** Shown to the tapper as a transient toast. Telegram caps it at 200
   *  characters. */
  text?: string;
}

export interface EditReplyMarkupArgs {
  chat_id: string;
  message_id: number;
  /** Omitted entirely to REMOVE the keyboard (Telegram's documented way). */
  reply_markup?: unknown;
}

/**
 * The fetch every Bot API call goes through. A read (`getFile`, and the file's
 * bytes) is sent again after a 429, a 5xx or a lost answer. A write is sent
 * again only after a 429, which Telegram answers before it acts, or a
 * connection that was never made; any other failure of it ends it as "may have
 * been applied". Which methods read is declared in package.json (`lf.kit.onlyReads`),
 * by method name. Telegram states a 429's wait in `parameters.retry_after` in
 * the body (the kit reads a `Retry-After` header first). Telegram's paths hold
 * the bot token, so the errors it throws and the retry lines it logs have it
 * taken out.
 */
export function retryingTelegramFetch(fetchImpl: typeof fetch, options: { botToken: string; log?: ModuleLog }): typeof fetch {
  const { botToken, log } = options;
  const retrying = retryingFetch(fetchImpl, {
    declared: requested,
    askedWaitSeconds: async (answer) => {
      const stated = retryAfterBody.safeParse(await answer.json().catch(() => undefined));
      return stated.success ? stated.data.parameters.retry_after : undefined;
    },
    ...(log === undefined ? {} : { onRetry: (note) => log.warn(withoutToken(`[telegram] ${note.because}; retry ${note.attempt}/${note.of} in ${note.waitMs}ms`, botToken)) }),
  });
  return async (input, init) => {
    try {
      return await retrying(input, init);
    } catch (error) {
      throw tokenRemoved(error, botToken);
    }
  };
}

/** The text with the bot token out of it, as it is in a URL and as a URL encodes it. */
function withoutToken(text: string, botToken: string): string {
  return text.split(botToken).join('<bot-token>').split(encodeURIComponent(botToken)).join('<bot-token>');
}

/** The same error without the bot token in its message or its causes' (the kit names a request by its path, and Telegram's path holds the token). */
function tokenRemoved(error: unknown, botToken: string, onTheWay: ReadonlySet<Error> = new Set()): unknown {
  if (!(error instanceof Error)) return error;
  const cause = causeWithoutToken(error.cause, botToken, new Set(onTheWay).add(error));
  const message = withoutToken(error.message, botToken);
  if (message === error.message && cause === error.cause) return error;
  const kept = cause === undefined ? undefined : { cause };
  if (error instanceof WriteMayHaveAppliedError) return new WriteMayHaveAppliedError(message, { ...kept, ...(error.status === undefined ? {} : { status: error.status }) });
  if (error instanceof WriteNotAppliedError) return new WriteNotAppliedError(message, { ...kept, ...(error.status === undefined ? {} : { status: error.status }) });
  if (error instanceof RetriesExhaustedError) return new RetriesExhaustedError(message, { ...error.details, cause });
  const replaced = new Error(message, kept);
  // The kit tells an abort from a failure by the error's name. Any other class the host's fetch throws has been wrapped by the kit's retry before it gets here.
  replaced.name = error.name;
  const code: unknown = Reflect.get(error, 'code');
  return typeof code === 'string' ? Object.assign(replaced, { code }) : replaced;
}

/** A cause is any value: an error is rebuilt, a loop back to an error on the way ends the chain, and anything else becomes its masked text. */
function causeWithoutToken(cause: unknown, botToken: string, onTheWay: ReadonlySet<Error>): unknown {
  if (cause === undefined || cause === null) return cause;
  if (cause instanceof Error) return onTheWay.has(cause) ? undefined : tokenRemoved(cause, botToken, onTheWay);
  if (typeof cause === 'string') return withoutToken(cause, botToken);
  return withoutToken(textOf(cause), botToken);
}

function textOf(value: unknown): string {
  try {
    return JSON.stringify(value) ?? String(value);
  } catch {
    return String(value);
  }
}

/** In a component a response body is an async iterable of chunks with no reader, and in Node a web stream is one too. */
function isChunks(body: unknown): body is AsyncIterable<Uint8Array> {
  return typeof body === 'object' && body !== null && typeof Reflect.get(body, Symbol.asyncIterator) === 'function';
}

/** Lets an answer's body go unread; a body a component has may have no way to be cancelled. */
async function discarded(body: unknown): Promise<void> {
  const cancel: unknown = typeof body === 'object' && body !== null ? Reflect.get(body, 'cancel') : undefined;
  if (typeof cancel === 'function') await Promise.resolve(Reflect.apply(cancel, body, [])).catch(() => undefined);
}

/** A 401 is Telegram refusing the bot token before it did anything; the text names the credential to reconnect. */
function refusedToken(method: string, write: boolean): Error {
  const text = `Telegram ${method} failed: HTTP 401, Telegram refused the bot token: reconnect the @lf/telegram credential`;
  return write ? new WriteNotAppliedError(text, { status: 401 }) : new Error(text);
}

/**
 * Minimal Telegram Bot API client. Base-URL-aware: `baseUrl` defaults to the
 * real Telegram host but the adapter passes the fake-channels base under the
 * dev loop. Text send, the webhook calls, the answers to a button, and the
 * `getFile` lookup `resolveFileRef` needs. Built fresh per write (no
 * cross-team token caching) to keep the bot token scoped to the call.
 */
export class TelegramClient {
  private readonly base: string;
  /** The host's fetch, retrying as `retryingTelegramFetch` says, and throwing nothing that quotes the bot token. */
  readonly fetch: typeof globalThis.fetch;

  constructor(
    private readonly botToken: string,
    baseUrl: string | undefined,
    /** The host's fetch: every Bot API call and file download goes through it. */
    hostFetch: typeof globalThis.fetch,
    options: { log?: ModuleLog } = {},
  ) {
    this.base = (baseUrl ?? TELEGRAM_REAL_BASE_URL).replace(/\/+$/, '');
    this.fetch = retryingTelegramFetch(hostFetch, { botToken, ...(options.log === undefined ? {} : { log: options.log }) });
  }

  /** The fully-qualified method URL: `<base>/bot<token>/<method>`. */
  methodUrl(method: string): string {
    return `${this.base}/bot${this.botToken}/${method}`;
  }

  /** The bytes URL for a resolved `file_path`: `<base>/file/bot<token>/<path>`.
   *  (Telegram serves file bytes from a `/file/bot<token>/` prefix, distinct
   *  from the method prefix.) */
  fileUrl(filePath: string): string {
    return `${this.base}/file/bot${this.botToken}/${filePath}`;
  }

  /** The answer to a download of a resolved `file_path`, its body not read. A read: sent again after a 429, a 5xx or a lost answer. */
  async downloadFile(filePath: string, called = 'file download'): Promise<Response> {
    try {
      return await this.fetch(this.fileUrl(filePath));
    } catch (error) {
      throw this.named(error, called);
    }
  }

  /**
   * A file's bytes as the chunks Telegram sends, and the type it names. Nothing
   * here holds the file. What fails says which file and the status, never the
   * URL, which holds the bot token: a body that breaks off midway says what broke
   * with the token taken out of every cause.
   */
  async download(file: { fileId: string; filePath: string }): Promise<{ body: AsyncIterable<Uint8Array>; contentType?: string }> {
    const { fileId, filePath } = file;
    const answer = await this.downloadFile(filePath, `download of file "${fileId}"`).catch((error: unknown) => {
      // A connection that never came reaches here as the kit's own text, which says no file.
      if (!(error instanceof Error) || error.name === 'AbortError' || error.message.includes(`"${fileId}"`)) throw error;
      throw new Error(`Telegram download of file "${fileId}" failed: ${error.message}`, { cause: error });
    });
    if (!answer.ok) {
      await discarded(answer.body);
      throw new Error(`Telegram download of file "${fileId}" (${filePath}) failed (status ${answer.status})`);
    }
    const body: unknown = answer.body;
    if (!isChunks(body)) throw new Error(`Telegram download of file "${fileId}" (${filePath}) came with no body`);
    const contentType = answer.headers.get('content-type');
    return { body: this.withoutTokenInFailure(body), ...(contentType === null ? {} : { contentType }) };
  }

  private async *withoutTokenInFailure(body: AsyncIterable<Uint8Array>): AsyncGenerator<Uint8Array> {
    try {
      for await (const chunk of body) yield chunk;
    } catch (error) {
      throw tokenRemoved(error, this.botToken);
    }
  }

  /** What the kit said about a call, under Telegram's name for it. The kit names a request by its path, which holds the token. */
  private named(error: unknown, what: string): unknown {
    if (!(error instanceof Error)) return error;
    const own = /^(?:GET|POST) \S+: /.exec(error.message);
    const rest = own === null ? error.message : error.message.slice(own[0].length);
    const message = `Telegram ${what} failed: ${rest}`;
    if (error instanceof WriteMayHaveAppliedError) return new WriteMayHaveAppliedError(message, { cause: error, ...(error.status === undefined ? {} : { status: error.status }) });
    if (error instanceof WriteNotAppliedError) return new WriteNotAppliedError(message, { cause: error, ...(error.status === undefined ? {} : { status: error.status }) });
    if (error instanceof RetriesExhaustedError) return new Error(message, { cause: error });
    return error;
  }

  private async call<T>(method: string, body: unknown, result: z.ZodType<T>): Promise<T> {
    const url = this.methodUrl(method);
    const write = !isRead('POST', url, requested);
    let res: Response;
    try {
      res = await this.fetch(url, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(body),
      });
    } catch (error) {
      throw this.named(error, method);
    }
    if (res.status === 401) throw refusedToken(method, write);
    // A write that timed out may have been acted on, and a 5xx that reaches here (the kit sends a 501 on) says nothing of it either.
    if (write && (res.status === 408 || res.status >= 500)) {
      throw new WriteMayHaveAppliedError(`Telegram ${method} failed: HTTP ${res.status}; the write may have been applied`, { status: res.status });
    }
    const envelope = telegramEnvelope.safeParse(await res.json().catch(() => undefined));
    if (!res.ok || !envelope.success || !envelope.data.ok) {
      const failure = envelope.success ? envelope.data : undefined;
      const text =
        `Telegram ${method} failed (status ${res.status}, code ` +
        `${failure?.error_code ?? 'n/a'}): ${withoutToken(failure?.description ?? 'unknown error', this.botToken)}`;
      if (!write) throw new Error(text);
      // Telegram refuses with a 4xx before it acts; a success status that carries no `ok` is not an answer to rely on.
      if (res.ok) throw new WriteMayHaveAppliedError(text);
      throw new WriteNotAppliedError(text, { status: res.status });
    }
    const answered = result.safeParse(envelope.data.result);
    if (answered.success) return answered.data;
    const text = `Telegram ${method} failed (status ${res.status}, code n/a): the answer has no usable result`;
    if (!write) throw new Error(text);
    throw new WriteMayHaveAppliedError(`${text}; the write may have been applied`);
  }

  /** Post a message to a chat. */
  async sendMessage(args: SendMessageArgs): Promise<TelegramSentMessage> {
    return this.call('sendMessage', args, sentMessageSchema);
  }

  /** Point the bot's webhook at `url`; Telegram echoes `secretToken` in
   *  `X-Telegram-Bot-Api-Secret-Token` on every delivery. */
  async setWebhook(args: { url: string; secretToken: string; allowedUpdates?: string[] }): Promise<boolean> {
    return this.call(
      'setWebhook',
      {
        url: args.url,
        secret_token: args.secretToken,
        ...(args.allowedUpdates !== undefined ? { allowed_updates: args.allowedUpdates } : {}),
      },
      z.boolean(),
    );
  }

  async deleteWebhook(): Promise<boolean> {
    return this.call('deleteWebhook', {}, z.boolean());
  }

  /** Resolve a `file_id` to a `File` (carrying the `file_path` the bytes live
   *  at). The first half of the two-step download (`getFile` → fetch path). */
  async getFile(fileId: string): Promise<TelegramFile> {
    return this.call('getFile', { file_id: fileId }, fileSchema);
  }

  /** MANDATORY answer to a button tap — Telegram spins a progress indicator on
   *  the tapper's client until this lands. Returns `true` on success (the Bot
   *  API's result for this method is the boolean itself). */
  async answerCallbackQuery(args: AnswerCallbackQueryArgs): Promise<boolean> {
    return this.call('answerCallbackQuery', args, z.boolean());
  }

  /** Replace (or, with `reply_markup` omitted, remove) the inline keyboard on
   *  an already-sent message. The Bot API answers with the edited message for a
   *  bot-sent message, so the result is deliberately untyped here. */
  async editMessageReplyMarkup(args: EditReplyMarkupArgs): Promise<unknown> {
    return this.call('editMessageReplyMarkup', args, z.unknown().refine((answer) => answer !== undefined));
  }
}

// ── The one create path ─────────────────────────────────────────────────

/** Where a Telegram send lands — derived from the parent link, never fields. */
export type TelegramWriteAnchor =
  | { kind: 'dm'; chatId: string }
  | { kind: 'reply'; chatId: string; replyToMessageId: number };

/**
 * Send the unified `Telegram Message`: a DM or a threaded reply, decided by
 * the anchor. Text-only in this pass (v1 send parity — media send is future
 * work and lands as a `File` field when it comes). The result's externalId
 * is the new message_id and its data carries `chat_id`, so a further reply
 * chained off the handle re-anchors without any field.
 *
 * `replyMarkup` rides through VERBATIM — Telegram's own `reply_markup`, no
 * wrapping and no typed shape, so a malformed keyboard surfaces as Telegram's
 * own loud 400 rather than as something we invented. Telegram accepts it on
 * every send endpoint, so there is nothing it excludes: unlike Slack, a
 * keyboard and an attachment compose on one message.
 */
export async function sendUnifiedTelegramMessage(input: {
  client: TelegramClient;
  log: ModuleLog;
  anchor: TelegramWriteAnchor;
  text: string;
  replyMarkup?: unknown;
}): Promise<WriteResult> {
  const { client, anchor, text } = input;
  const replyMarkup = asReplyMarkupValue(input.replyMarkup);
  const sent = await client.sendMessage({
    chat_id: anchor.chatId,
    text,
    ...(anchor.kind === 'reply' ? { reply_to_message_id: anchor.replyToMessageId } : {}),
    ...(replyMarkup !== undefined ? { reply_markup: replyMarkup } : {}),
  });
  input.log.info(
    `[TelegramAdapter.write] sent message ${sent.message_id} to chat ${anchor.chatId}` +
      (anchor.kind === 'reply' ? ` (reply to ${anchor.replyToMessageId})` : ''),
  );
  return {
    adapterType: TELEGRAM_ADAPTER_TYPE,
    externalId: String(sent.message_id),
    data: {
      message_id: String(sent.message_id),
      chat_id: anchor.chatId,
      text,
      name: text,
    },
  };
}

/**
 * The only validation `Reply Markup` gets: it must be a single OBJECT — no
 * per-key typing of Telegram's keyboard shapes (that is the deliberate cost of
 * verbatim passthrough; a wrong key comes back as Telegram's own 400 with its
 * own description). `undefined`/`null` and `{}` all mean "no keyboard", so
 * `Reply Markup: {}` behaves like the field was never set rather than sending
 * an empty markup object.
 */
function asReplyMarkupValue(raw: unknown): Record<string, unknown> | undefined {
  if (raw === undefined || raw === null) return undefined;
  if (typeof raw !== 'object' || Array.isArray(raw)) {
    throw new Error(
      `TelegramAdapter.createRecord: Reply Markup must be a single Telegram reply_markup object, got ${describeMarkupValue(raw)}.`,
    );
  }
  const markup = raw as Record<string, unknown>;
  return Object.keys(markup).length > 0 ? markup : undefined;
}

function describeMarkupValue(raw: unknown): string {
  if (typeof raw === 'string') return `the string "${raw}"`;
  if (Array.isArray(raw)) return 'a list (the keyboard rows go inside `inline_keyboard`)';
  return `a ${typeof raw}`;
}
