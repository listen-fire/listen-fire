// Gmail HTTP transport — the one owner of the wire shape for the adapter and
// its poll.
//
// The mailbox is reached one of two ways, and the credential says which:
//
//   OAUTH — somebody signed in as the mailbox; the token is that sign-in's,
//     and the scopes Google granted ride beside it. Google confines the token
//     to that one address.
//   DELEGATED — the host's service account acts as the address, granted once
//     by a Workspace admin. The host mints a token per scope, so a grant that
//     covers reads but not sends fails only the send.
//
// The client holds only the tokens its caller hands it, per call, never a
// refresh token: whoever hands them over keeps them fresh (the module's host,
// or the platform's own token clients for the platform's other callers).
// Each call is a plain request to Gmail's REST paths through the caller's fetch,
// sent again where the kit's standard says it may be (`retryingFetch`): a read
// after a 429, a 5xx (not 501) or a network error, a send or a draft only after
// a 429 or a connection that was never made, since a send answered 500 may have
// been applied. A 429 or 503 waits the `Retry-After` Google states; any other
// wait is exponential with full jitter. Four tries in all, at most 20 s of
// waiting.
//
// Every reply is parsed here with zod, so the schemas below are what the rest
// of the module trusts, and an unparseable reply fails loudly at the boundary
// instead of reading as a message with no subject.

import { retryingFetch, type RetryFetchOptions } from 'module-kit/retry_fetch';
import { WriteMayHaveAppliedError, WriteNotAppliedError } from 'module-kit/write_outcome';
import type { WriteOutcome } from 'engine-contracts';
import { CredentialRefusedError } from 'module-kit/adapter_protocol';
import { z } from 'zod';

import { Base64TooLongError, decodeBase64Exactly } from './base64';

/** The scopes a mailbox is reached through: read and send, and compose only
 *  where the sign-in opted into drafts (`GMAIL_DRAFTS_SCOPES`). */
export const GMAIL_READONLY_SCOPE = 'https://www.googleapis.com/auth/gmail.readonly';
export const GMAIL_SEND_SCOPE = 'https://www.googleapis.com/auth/gmail.send';
export const GMAIL_COMPOSE_SCOPE = 'https://www.googleapis.com/auth/gmail.compose';
export const GMAIL_SCOPES = [GMAIL_READONLY_SCOPE, GMAIL_SEND_SCOPE] as const;
export const GMAIL_DRAFTS_SCOPES = [...GMAIL_SCOPES, GMAIL_COMPOSE_SCOPE] as const;

/** How a mailbox was connected. */
export const GMAIL_CONNECT_METHODS = ['oauth', 'delegated'] as const;
export type GmailConnectMethod = (typeof GMAIL_CONNECT_METHODS)[number];

/** Which scope a call needs. */
export type GmailScope = 'read' | 'send' | 'compose';

/** The mailbox's own address in Gmail's paths: "the authenticated user", which
 *  under delegation IS the impersonated mailbox. */
const SELF = 'me';

/** Gmail's ceiling on one `messages.list` page. */
export const GMAIL_MAX_PAGE = 500;

/** The Gmail REST root, which the dev loop's fake replaces. */
const GMAIL_ROOT = 'https://gmail.googleapis.com';

/** The most a message may weigh to be sent or kept as a draft: Google's 25 MB
 *  for one message (support.google.com/mail/answer/6584), taken as 25,000,000
 *  bytes so it is never past Google's figure, and counted on the message as it
 *  is sent: headers, text and files base64 encoded with their line breaks,
 *  before the base64url of the `raw` field. Past this it is refused by name
 *  before anything is sent. */
export const GMAIL_MAX_MESSAGE_BYTES = 25_000_000;

// ── Wire shapes ─────────────────────────────────────────────────────────────

const headerSchema = z.object({
  name: z.string().nullish(),
  value: z.string().nullish(),
});

const partBodySchema = z.object({
  attachmentId: z.string().nullish(),
  size: z.number().nullish(),
  data: z.string().nullish(),
});

/**
 * A MIME part. Gmail nests these arbitrarily deep (a `multipart/mixed` holding
 * a `multipart/alternative` holding the two body alternatives), so the schema is
 * recursive and the decode walks it.
 */
export interface GmailPart {
  partId?: string | null;
  mimeType?: string | null;
  filename?: string | null;
  headers?: z.infer<typeof headerSchema>[] | null;
  body?: z.infer<typeof partBodySchema> | null;
  parts?: GmailPart[] | null;
}

export const gmailPartSchema: z.ZodType<GmailPart> = z.lazy(() =>
  z.object({
    partId: z.string().nullish(),
    mimeType: z.string().nullish(),
    filename: z.string().nullish(),
    headers: z.array(headerSchema).nullish(),
    body: partBodySchema.nullish(),
    parts: z.array(gmailPartSchema).nullish(),
  }),
);

export const gmailMessageSchema = z.object({
  id: z.string(),
  threadId: z.string().nullish(),
  labelIds: z.array(z.string()).nullish(),
  snippet: z.string().nullish(),
  historyId: z.string().nullish(),
  /** Epoch milliseconds, as a string. */
  internalDate: z.string().nullish(),
  sizeEstimate: z.number().nullish(),
  payload: gmailPartSchema.nullish(),
  /** Only on `format: 'raw'` — the whole RFC 822 message, base64url. */
  raw: z.string().nullish(),
});
export type GmailMessage = z.infer<typeof gmailMessageSchema>;

const messageRefSchema = z.object({
  id: z.string(),
  threadId: z.string().nullish(),
});
export type GmailMessageRef = z.infer<typeof messageRefSchema>;

/** A message history reports as added, with the id of the history record that
 *  added it — the point a reader that stops part way through resumes from. */
export type GmailHistoryAddition = GmailMessageRef & { historyId?: string };

/** One label history reports as added to a message, one entry per label. */
export type GmailLabelAddition = GmailHistoryAddition & { label: string };

/** The kinds of change a history read asks for. */
export type GmailHistoryType = 'messageAdded' | 'labelAdded';

const messageListSchema = z.object({
  messages: z.array(messageRefSchema).nullish(),
  nextPageToken: z.string().nullish(),
  resultSizeEstimate: z.number().nullish(),
});

export const gmailProfileSchema = z.object({
  emailAddress: z.string(),
  messagesTotal: z.number().nullish(),
  threadsTotal: z.number().nullish(),
  historyId: z.string(),
});
export type GmailProfile = z.infer<typeof gmailProfileSchema>;

const historyRecordSchema = z.object({
  id: z.string().nullish(),
  messagesAdded: z
    .array(z.object({ message: messageRefSchema.nullish() }))
    .nullish(),
  labelsAdded: z
    .array(z.object({ message: messageRefSchema.nullish(), labelIds: z.array(z.string()).nullish() }))
    .nullish(),
});

const historyListSchema = z.object({
  history: z.array(historyRecordSchema).nullish(),
  nextPageToken: z.string().nullish(),
  historyId: z.string().nullish(),
});

const labelListSchema = z.object({
  labels: z.array(z.object({ id: z.string(), name: z.string(), type: z.string().nullish() })).nullish(),
});
/** A label the mailbox has: its id (what history and a message carry) and
 *  its name (what a person sees, and what Gmail's search takes). */
export interface GmailLabel {
  id: string;
  name: string;
}

const attachmentSchema = z.object({
  size: z.number().nullish(),
  data: z.string().nullish(),
});

/** What `users.messages.send` hands back — the message as Gmail now holds it,
 *  which is where the REAL id comes from. */
const sentMessageSchema = z.object({
  id: z.string(),
  threadId: z.string().nullish(),
  labelIds: z.array(z.string()).nullish(),
});
export type GmailSentMessage = z.infer<typeof sentMessageSchema>;

/** What `users.drafts.create` hands back: the draft's own id, and the message
 *  it holds. */
const draftSchema = z.object({
  id: z.string(),
  message: z.object({ id: z.string(), threadId: z.string().nullish() }).nullish(),
});
export type GmailDraft = z.infer<typeof draftSchema>;

// ── Errors ──────────────────────────────────────────────────────────────────

/** Why a Gmail call failed, in the terms the callers actually branch on. */
export type GmailFailure =
  /** The mailbox refused the impersonation — delegation is not granted. */
  | 'delegation'
  /** The token request for `gmail.send` was refused — reads still work, only
   *  the send scope is missing from the grant. */
  | 'missing_send_scope'
  /** The mailbox may not keep drafts: the compose scope was never granted. */
  | 'missing_compose_scope'
  /** Google accepted the impersonation but the address is not a mailbox. */
  | 'no_such_mailbox'
  /** `history.list` was given a marker Gmail has since dropped. */
  | 'history_expired'
  /** Google refused the call for going over a rate or a day's quota (a 403 whose
   *  reason says so), which is not a scope the grant lacks. */
  | 'rate_limited'
  | 'other';

export class GmailApiError extends Error {
  /** What the failure says of a write, named for the host (the kit's own errors carry it the same way). Absent on a read. */
  readonly writeOutcome?: WriteOutcome;
  constructor(
    readonly failure: GmailFailure,
    readonly status: number | undefined,
    readonly operation: string,
    readonly detail: string,
    writeOutcome?: WriteOutcome,
  ) {
    super(`Gmail ${operation} failed (${failure}${status ? ` ${status}` : ''}): ${detail}`);
    this.name = 'GmailApiError';
    if (writeOutcome !== undefined) this.writeOutcome = writeOutcome;
  }
}

/** What a failed status says of a write: a 4xx is Google refusing it (a 408 says only that the request timed out), anything else does not say. */
export function outcomeOfStatus(status: number | undefined): WriteOutcome {
  return status !== undefined && status >= 400 && status < 500 && status !== 408 ? 'not_applied' : 'may_have_applied';
}

/** Gmail answered a request with a status that is not a success. */
export class GmailHttpFailure extends Error {
  /** What Google said, as far as it said it: its error message, or the
   *  answer's own text, or the status alone. */
  readonly detail: string;
  /** The reason Google gave for refusing a call that went over a rate or a quota, if it did. */
  readonly rateLimit: string | undefined;
  constructor(
    readonly status: number,
    answer: string,
  ) {
    const detail = describeAnswer(status, answer);
    super(detail);
    this.name = 'GmailHttpFailure';
    this.detail = detail;
    this.rateLimit = rateLimitReason(answer);
  }
}

/** Reasons Google gives (in `error.errors[].reason`, or `error.details[].reason`) for a 403 that is a rate or a quota and not a refused token. */
const RATE_LIMIT_REASONS = new Set(['ratelimitexceeded', 'userratelimitexceeded', 'dailylimitexceeded']);
/** Of those, the ones that a wait of seconds can cure; a day's quota is not. */
const RETRYABLE_RATE_LIMIT_REASONS = new Set(['ratelimitexceeded', 'userratelimitexceeded']);

const normalizedReason = (reason: string): string => reason.replace(/_/g, '').toLowerCase();

function rateLimitReason(answer: string): string | undefined {
  let parsed: unknown;
  try {
    parsed = JSON.parse(answer);
  } catch {
    return undefined;
  }
  const error = prop(parsed, 'error');
  for (const key of ['errors', 'details']) {
    const entries = prop(error, key);
    if (!Array.isArray(entries)) continue;
    for (const entry of entries) {
      const reason = text(prop(entry, 'reason'));
      if (RATE_LIMIT_REASONS.has(normalizedReason(reason))) return reason;
    }
  }
  return undefined;
}

/** Google's error message from a JSON answer (`{ error: { message } }`, or an
 *  OAuth style `{ error, error_description }`), else the answer's first 300
 *  characters, else the status. */
function describeAnswer(status: number, answer: string): string {
  try {
    const parsed: unknown = JSON.parse(answer);
    const nested = text(prop(prop(parsed, 'error'), 'message'));
    if (nested !== '') return nested;
    const description = text(prop(parsed, 'error_description'));
    if (description !== '') return description;
    const code = text(prop(parsed, 'error'));
    if (code !== '') return code;
  } catch {
    // Not JSON: the text is what Google said.
  }
  const said = answer.trim().slice(0, 300);
  return said === '' ? `HTTP ${status}` : said;
}

/** Read a property off a value that may be anything — the shape of a thrown
 *  error is not something the type system knows. */
function prop(value: unknown, key: string): unknown {
  return typeof value === 'object' && value !== null ? Reflect.get(value, key) : undefined;
}

function text(value: unknown): string {
  return typeof value === 'string' ? value : '';
}

function statusOf(err: unknown): number | undefined {
  const status = prop(err, 'status');
  return typeof status === 'number' ? status : undefined;
}

function messageOf(err: unknown): string {
  return err instanceof GmailHttpFailure ? err.detail : text(prop(err, 'message'));
}

/**
 * Classify a failure of a Gmail call: Google's answer (`GmailHttpFailure`), the
 * retries given up (`RetriesExhaustedError`, which carries the last status), a
 * token that could not be had, or an error from the host's fetch.
 *
 * The two connect-time failures are told apart by WHERE they happen: an
 * impersonation Google never agreed to is refused at the token exchange, which
 * the auth library reports as `unauthorized_client`; an address Google is happy
 * to impersonate but that owns no mailbox reaches Gmail and comes back 400/404.
 * That difference is the whole diagnostic a user needs, so it is decided once,
 * here.
 *
 * A token refusal on `users.messages.send` is reported separately
 * (`missing_send_scope`) rather than as `delegation`: each Gmail call asks for
 * exactly the one scope it needs, so a refused SEND token means the grant
 * covers reads but not sends — Google reports it the same way it reports "no
 * delegation at all", and which scope set was being requested is the only
 * signal that tells the two apart.
 */
export function classifyGmailError(err: unknown, operation: string): GmailApiError {
  if (err instanceof GmailApiError) return err;
  const status = statusOf(err);
  const detail = messageOf(err) || String(err);
  const lower = detail.toLowerCase();

  if (err instanceof GmailHttpFailure && status === 403 && err.rateLimit !== undefined) {
    return new GmailApiError('rate_limited', status, operation, `Google's rate limit was reached (${err.rateLimit}): ${detail}`);
  }

  const tokenRefused =
    lower.includes('unauthorized_client') ||
    lower.includes('invalid_grant') ||
    status === 401 ||
    status === 403;
  if (tokenRefused) {
    switch (operation) {
      case 'users.messages.send':
        return new GmailApiError('missing_send_scope', status, operation, detail);
      case 'users.drafts.create':
        return new GmailApiError('missing_compose_scope', status, operation, detail);
      default:
        return new GmailApiError('delegation', status, operation, detail);
    }
  }
  if (operation === 'history.list' && status === 404) {
    return new GmailApiError('history_expired', status, operation, detail);
  }
  if (status === 400 || status === 404) {
    return new GmailApiError('no_such_mailbox', status, operation, detail);
  }
  return new GmailApiError('other', status, operation, detail);
}

/** What a deployment reads when a send fails because the mailbox holds
 *  `gmail.readonly` and not `gmail.send`. Names the mailbox and the scope, and
 *  says reads are unaffected — the one thing a "send failed" message must not
 *  do here is suggest the mailbox is disconnected. The remedy differs by
 *  method: a sign-in asks for the scope only when the installation enabled
 *  sending, while a delegated grant is the admin's to widen. */
export function gmailMissingSendScopeMessage(
  mailbox: string,
  method: GmailConnectMethod = 'delegated',
): string {
  const head =
    `${mailbox} does not hold ${GMAIL_SEND_SCOPE}, so this mailbox cannot send ` +
    'mail. Reads still work — ';
  switch (method) {
    case 'oauth':
      return (
        head +
        'the sign-in never asked for it. Set GMAIL_SEND_ENABLED=true on this ' +
        'installation and reconnect the mailbox.'
      );
    case 'delegated':
      return (
        head +
        "ask a Workspace admin to add the send scope alongside the read one on " +
        "this deployment's domain wide delegation."
      );
    default:
      return head + String(unreachable(method));
  }
}

/** What a deployment reads when a draft fails because the mailbox does not
 *  hold `gmail.compose`. Drafts are opted into at sign-in, so the remedy is
 *  signing in again with drafts enabled; reads (and sends) are unaffected. */
export function gmailMissingComposeScopeMessage(
  mailbox: string,
  method: GmailConnectMethod = 'delegated',
): string {
  const head =
    `${mailbox} does not hold ${GMAIL_COMPOSE_SCOPE}, so this mailbox cannot keep ` +
    'drafts. Reads still work — ';
  switch (method) {
    case 'oauth':
      return (
        head +
        'drafts are opted into at sign-in, and this one did not. Sign the mailbox ' +
        'in again with drafts enabled, under the `gmail_drafts` credential (with ' +
        'listen-fire: `listen-fire credential delete <name>`, then `listen-fire credential add --module ' +
        'gmail <name> --credential gmail_drafts`).'
      );
    case 'delegated':
      return (
        head +
        "ask a Workspace admin to add the compose scope to this deployment's " +
        'domain wide delegation.'
      );
    default:
      return head + String(unreachable(method));
  }
}

function unreachable(value: never): unknown {
  return value;
}

// ── The client ──────────────────────────────────────────────────────────────

/** Whose mailbox a client reaches, and how it was connected. */
export interface GmailMailboxIdentity {
  mailbox: string;
  method: GmailConnectMethod;
  /** OAUTH only: the scopes the sign-in was granted. */
  grantedScopes?: readonly string[];
}

export interface GmailApiClientOptions {
  /** The current access token for one scope, asked for per call. A token the
   *  caller cannot have (a delegated grant without the send scope) is a
   *  rejection: a `GmailApiError` when the caller knows why. */
  accessToken: (scope: GmailScope) => Promise<string>;
  fetch: typeof fetch;
  /** The test-harness redirect (the dev loop's fake): Google's root URL. The
   *  fake serves `/gmail/v1/*` from its root. */
  baseUrl?: string;
  /** The kit's retry options, for a test to collapse the waits. */
  retry?: RetryFetchOptions;
}

/** One call to Gmail: what it is, the scope it needs, and the request. */
interface GmailCall<T> {
  operation: string;
  scope: GmailScope;
  schema: z.ZodType<T>;
  path: string;
  /** In the order sent; a name may repeat. */
  query?: ReadonlyArray<readonly [string, string]>;
  /** Present for a POST. */
  json?: unknown;
}

const encodeQuery = (pairs: ReadonlyArray<readonly [string, string]>): string =>
  pairs.length === 0 ? '' : `?${pairs.map(([name, value]) => `${encodeURIComponent(name)}=${encodeURIComponent(value)}`).join('&')}`;

/** `/gmail/v1/users/me/<rest>`, with each piece after `users/me/` encoded. */
const mePath = (...pieces: string[]): string => `/gmail/v1/users/${SELF}/${pieces.map(encodeURIComponent).join('/')}`;

/** How many bytes a base64url text with no line breaks in it decodes to. */
const decodedLength = (base64url: string): number => Math.floor((base64url.replace(/=+$/, '').length * 3) / 4);

/** How long a failed answer's body is waited for: a vendor may send its status
 *  and stall the rest. */
const ANSWER_DEADLINE_MS = 2000;

/** What Google said with a failed status, or nothing if its body is not read in time. */
async function answerText(response: Response): Promise<string> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const gaveUp = new Promise<string>((done) => {
    timer = setTimeout(() => done(''), ANSWER_DEADLINE_MS);
  });
  try {
    return await Promise.race([response.text().catch(() => ''), gaveUp]);
  } finally {
    clearTimeout(timer);
  }
}

/**
 * A fetch whose 403 for a rate that a wait cures reads as a 429, which is the
 * answer the kit's retry sends a read again after (and waits as Google's
 * `Retry-After` says, if it does). Only a read is given this: a write that went
 * over a rate stays a 403 and is reported as not applied.
 */
function readsRateLimitAs429(inner: typeof fetch): typeof fetch {
  return async (input, init) => {
    const response = await inner(input, init);
    if (response.status !== 403) return response;
    const reason = rateLimitReason(await answerText(response.clone()));
    if (reason === undefined || !RETRYABLE_RATE_LIMIT_REASONS.has(normalizedReason(reason))) return response;
    return new Proxy(response, {
      get(target, property) {
        if (property === 'status') return 429;
        if (property === 'ok') return false;
        const value: unknown = Reflect.get(target, property, target);
        return typeof value === 'function' ? value.bind(target) : value;
      },
    });
  };
}

/** Gmail for ONE mailbox. */
export class GmailApiClient {
  private readonly root: string;
  private readonly send: typeof fetch;
  private readonly sendRead: typeof fetch;

  constructor(
    readonly credentials: GmailMailboxIdentity,
    private readonly options: GmailApiClientOptions,
  ) {
    this.root = (options.baseUrl ?? GMAIL_ROOT).replace(/\/+$/, '');
    this.send = retryingFetch(options.fetch, options.retry);
    this.sendRead = retryingFetch(readsRateLimitAs429(options.fetch), options.retry);
  }

  /** One request to Gmail with the bearer token of the scope the call needs,
   *  its answer parsed. A failed answer becomes a `GmailApiError`; a write the
   *  kit could not send again safely keeps its own error, which says whether
   *  it was applied. */
  private async call<T>(call: GmailCall<T>): Promise<T> {
    const write = call.json !== undefined;
    let token = '';
    // The token is kept out of every error text: a vendor or a connection may repeat what was sent.
    const mask = (text: string): string => (token === '' ? text : text.split(token).join('[token]'));
    // The kit's own errors repeat what the connection said; one that names the token is made again without it, and without its cause.
    const withoutToken = <E extends WriteNotAppliedError | WriteMayHaveAppliedError>(error: E, made: new (message: string, options?: { status?: number }) => E): E => {
      const named = [error.message, String(error.cause ?? '')].some((text) => token !== '' && text.includes(token));
      return named ? new made(mask(error.message), error.status === undefined ? undefined : { status: error.status }) : error;
    };
    const failed = (error: unknown, outcome: WriteOutcome | undefined): GmailApiError => {
      const classified = classifyGmailError(error, call.operation);
      const detail = mask(classified.detail);
      return new GmailApiError(classified.failure, classified.status, classified.operation, detail, write ? outcome : undefined);
    };
    try {
      token = await this.options.accessToken(call.scope);
    } catch (error) {
      // Nothing was sent.
      throw failed(error, 'not_applied');
    }
    let response: Response;
    try {
      response = await (write ? this.send : this.sendRead)(`${this.root}${call.path}${encodeQuery(call.query ?? [])}`, {
        method: write ? 'POST' : 'GET',
        headers: { Authorization: `Bearer ${token}`, ...(write ? { 'Content-Type': 'application/json' } : {}) },
        ...(write ? { body: JSON.stringify(call.json) } : {}),
        // The bearer header must never follow a redirect to another host; a 3xx is read below as a failed answer.
        redirect: 'manual',
      });
    } catch (error) {
      if (error instanceof WriteNotAppliedError) throw withoutToken(error, WriteNotAppliedError);
      if (error instanceof WriteMayHaveAppliedError) throw withoutToken(error, WriteMayHaveAppliedError);
      throw failed(error, 'may_have_applied');
    }
    if (!response.ok) {
      const failure = failed(new GmailHttpFailure(response.status, await answerText(response)), outcomeOfStatus(response.status));
      // The host holds the refresh token: it asks Google for a new access token and calls again, a write too, since Google answered before it did anything.
      if (response.status === 401) throw new CredentialRefusedError(`${failure.message}. Google refused the access token: reconnect the @lf/gmail credential.`);
      throw failure;
    }
    let payload: unknown;
    try {
      payload = await response.json();
    } catch (error) {
      throw failed(error, 'may_have_applied');
    }
    try {
      return call.schema.parse(payload);
    } catch (error) {
      if (!write) throw error;
      throw failed(error, 'may_have_applied');
    }
  }

  /** Whether this mailbox may send. Under a sign-in the granted scopes say so
   *  outright; under delegation nothing local knows, so the answer is "ask
   *  Google" — which is what the send then does. */
  canSend(): boolean {
    return this.credentials.method === 'oauth'
      ? (this.credentials.grantedScopes ?? []).includes(GMAIL_SEND_SCOPE)
      : true;
  }

  /** Whether this mailbox may keep drafts: the sign-in's granted scopes say
   *  so; under delegation only Google knows, so the draft asks. */
  canDraft(): boolean {
    return this.credentials.method === 'oauth'
      ? (this.credentials.grantedScopes ?? []).includes(GMAIL_COMPOSE_SCOPE)
      : true;
  }

  /** The mailbox's own profile — the connect-time proof that the connection
   *  works AND the source of the first poll's change marker. */
  async getProfile(): Promise<GmailProfile> {
    return this.call({ operation: 'users.getProfile', scope: 'read', schema: gmailProfileSchema, path: mePath('profile') });
  }

  /** Every label the mailbox has, system and user alike. */
  async listLabels(): Promise<GmailLabel[]> {
    const page = await this.call({ operation: 'users.labels.list', scope: 'read', schema: labelListSchema, path: mePath('labels') });
    return (page.labels ?? []).map(({ id, name }) => ({ id, name }));
  }

  /** One page of message ids matching a Gmail search query. */
  async listMessages(input: {
    query?: string;
    labelIds?: readonly string[];
    maxResults?: number;
    pageToken?: string;
    /** Gmail's search leaves Spam and Trash out unless this is set. */
    includeSpamTrash?: boolean;
  }): Promise<{ messages: GmailMessageRef[]; nextPageToken?: string }> {
    const page = await this.call({
      operation: 'users.messages.list',
      scope: 'read',
      schema: messageListSchema,
      path: mePath('messages'),
      query: [
        ...(input.query !== undefined ? [['q', input.query] as const] : []),
        ...(input.labelIds ?? []).map((id) => ['labelIds', id] as const),
        ...(input.maxResults !== undefined ? [['maxResults', String(Math.min(input.maxResults, GMAIL_MAX_PAGE))] as const] : []),
        ...(input.pageToken !== undefined ? [['pageToken', input.pageToken] as const] : []),
        ...(input.includeSpamTrash === true ? [['includeSpamTrash', 'true'] as const] : []),
      ],
    });
    return {
      messages: page.messages ?? [],
      ...(page.nextPageToken ? { nextPageToken: page.nextPageToken } : {}),
    };
  }

  /** One message, with its MIME tree. */
  async getMessage(id: string): Promise<GmailMessage> {
    return this.call({ operation: 'users.messages.get', scope: 'read', schema: gmailMessageSchema, path: mePath('messages', id), query: [['format', 'full']] });
  }

  /** One message as the raw RFC 822 bytes, base64url — what a forward or an
   *  archive wants, and what the fake serves under `format=raw`. */
  async getRawMessage(id: string): Promise<GmailMessage> {
    return this.call({ operation: 'users.messages.get(raw)', scope: 'read', schema: gmailMessageSchema, path: mePath('messages', id), query: [['format', 'raw']] });
  }

  /**
   * The messages added to a label, and the labels added to its messages, since
   * a change marker — one read, since both are records in the one history.
   *
   * Throws `history_expired` when Gmail has dropped the marker — about a week
   * of inactivity is enough — which the poll answers by resyncing from the last
   * seen time rather than failing forever.
   */
  async listHistory(input: {
    startHistoryId: string;
    labelId?: string;
    pageToken?: string;
    /** Default: arrivals only. */
    types?: readonly GmailHistoryType[];
  }): Promise<{
    added: GmailHistoryAddition[];
    labelled: GmailLabelAddition[];
    nextPageToken?: string;
    historyId?: string;
  }> {
    const page = await this.call({
      operation: 'history.list',
      scope: 'read',
      schema: historyListSchema,
      path: mePath('history'),
      query: [
        ['startHistoryId', input.startHistoryId],
        ...(input.types ?? ['messageAdded']).map((type) => ['historyTypes', type] as const),
        ...(input.labelId !== undefined ? [['labelId', input.labelId] as const] : []),
        ...(input.pageToken !== undefined ? [['pageToken', input.pageToken] as const] : []),
      ],
    });
    const added: GmailHistoryAddition[] = [];
    const labelled: GmailLabelAddition[] = [];
    for (const record of page.history ?? []) {
      const at = record.id ? { historyId: record.id } : {};
      for (const entry of record.messagesAdded ?? []) {
        if (!entry.message) continue;
        added.push({ ...entry.message, ...at });
      }
      for (const entry of record.labelsAdded ?? []) {
        if (!entry.message) continue;
        const { id, threadId } = entry.message;
        for (const label of entry.labelIds ?? []) {
          labelled.push({ id, ...(threadId != null ? { threadId } : {}), ...at, label });
        }
      }
    }
    return {
      added,
      labelled,
      ...(page.nextPageToken ? { nextPageToken: page.nextPageToken } : {}),
      ...(page.historyId ? { historyId: page.historyId } : {}),
    };
  }

  /**
   * Send a message as the connected mailbox.
   *
   * The whole message travels as one base64url RFC 2822 blob (`compose.ts`
   * builds it) — Gmail has no field-by-field send. `threadId` is the ONE thing
   * beside the bytes that Gmail decides on: given one, it files the message in
   * that conversation, which is what makes a reply a reply on Gmail's side
   * rather than only in the headers.
   */
  async sendMessage(input: { raw: string; threadId?: string }): Promise<GmailSentMessage> {
    // A sign-in that was never granted the send scope is a fact we already
    // hold, so it is answered here rather than by sending Google a message it
    // will refuse. Google's own refusal stays the backstop — this only moves
    // the failure to where the reason is known.
    if (this.credentials.method === 'oauth' && !this.canSend()) {
      throw new GmailApiError(
        'missing_send_scope',
        undefined,
        'users.messages.send',
        `the sign-in for ${this.credentials.mailbox} granted ` +
          `${(this.credentials.grantedScopes ?? []).join(', ') || 'no scopes'}`,
      );
    }
    refuseOversize(input.raw, 'users.messages.send');
    return this.call({
      operation: 'users.messages.send',
      scope: 'send',
      schema: sentMessageSchema,
      path: mePath('messages', 'send'),
      json: { raw: input.raw, ...(input.threadId !== undefined ? { threadId: input.threadId } : {}) },
    });
  }

  /**
   * Keep a message in the mailbox unsent, as a draft a person finishes and
   * sends. The same one blob a send takes; `threadId` files a reply draft in
   * its conversation.
   */
  async createDraft(input: { raw: string; threadId?: string }): Promise<GmailDraft> {
    // As with a send: a sign-in that never opted into drafts is refused here,
    // where the reason is known; Google's own refusal stays the backstop.
    if (this.credentials.method === 'oauth' && !this.canDraft()) {
      throw new GmailApiError(
        'missing_compose_scope',
        undefined,
        'users.drafts.create',
        `the sign-in for ${this.credentials.mailbox} granted ` +
          `${(this.credentials.grantedScopes ?? []).join(', ') || 'no scopes'}`,
      );
    }
    refuseOversize(input.raw, 'users.drafts.create');
    return this.call({
      operation: 'users.drafts.create',
      scope: 'compose',
      schema: draftSchema,
      path: mePath('drafts'),
      json: { message: { raw: input.raw, ...(input.threadId !== undefined ? { threadId: input.threadId } : {}) } },
    });
  }

  /** One attachment's bytes, base64url. Fetched on demand: Gmail serves them
   *  separately from the message, so a movement that never reads a file never
   *  pays for one. Gmail answers them as text inside JSON, so they pass through
   *  memory whole: past `maxBytes` the text is not decoded and the call fails.
   *
   *  The bytes are checked against the two sizes Gmail gives: the answer's own
   *  `size` and `listedSize`, the one in the message's list of parts. Text that
   *  is not base64, an answer with no data, or a length that is not those sizes
   *  fails: a file that is short is never stored as the attachment. */
  async getAttachment(input: { messageId: string; attachmentId: string; maxBytes: number; listedSize?: number }): Promise<Uint8Array> {
    const part = await this.call({
      operation: 'users.messages.attachments.get',
      scope: 'read',
      schema: attachmentSchema,
      path: mePath('messages', input.messageId, 'attachments', input.attachmentId),
    });
    const sizes = [
      ...(typeof part.size === 'number' ? [{ size: part.size, from: "Gmail's answer for the attachment gives its size as" }] : []),
      ...(input.listedSize !== undefined ? [{ size: input.listedSize, from: "the message's list of parts gives the size as" }] : []),
    ];
    if (part.data === undefined || part.data === null || part.data === '') {
      if (sizes.length > 0 && sizes.every(({ size }) => size === 0)) return new Uint8Array();
      throw new GmailAttachmentUnreadableError(
        sizes.length === 0 ? 'Gmail answered with no bytes and no size' : `Gmail answered with no bytes, and its size is ${sizes.map(({ size }) => size).join(' or ')}`,
      );
    }
    let decoded: Uint8Array;
    try {
      decoded = decodeBase64Exactly(part.data, { limit: input.maxBytes });
    } catch (error) {
      if (error instanceof Base64TooLongError) throw new GmailAttachmentTooLargeError(error.bytes, input.maxBytes);
      throw new GmailAttachmentUnreadableError(`its bytes are not base64 (${error instanceof Error ? error.message : String(error)})`);
    }
    for (const { size, from } of sizes) {
      if (size !== decoded.length) throw new GmailAttachmentUnreadableError(`${decoded.length} bytes arrived, but ${from} ${size}`);
    }
    return decoded;
  }
}

/** The attachment's bytes cannot be taken as the attachment: said in `reason`, which follows "could not be stored:". */
export class GmailAttachmentUnreadableError extends Error {
  constructor(readonly reason: string) {
    super(`the attachment could not be stored: ${reason}`);
    this.name = 'GmailAttachmentUnreadableError';
  }
}

/** An attachment is longer than the caller allows; nothing was decoded. */
export class GmailAttachmentTooLargeError extends Error {
  constructor(
    readonly bytes: number,
    readonly limit: number,
  ) {
    super(`the attachment is ${bytes} bytes, past the limit of ${limit}`);
    this.name = 'GmailAttachmentTooLargeError';
  }
}

/** A message past `GMAIL_MAX_MESSAGE_BYTES` is not sent: nothing reached Gmail. */
function refuseOversize(raw: string, operation: string): void {
  refuseOversizeBytes(decodedLength(raw), operation);
}

/** The same refusal for a message counted in bytes before it is joined, so that
 *  a message that is too large is never held whole. */
export function refuseOversizeBytes(bytes: number, operation?: string): void {
  if (bytes > GMAIL_MAX_MESSAGE_BYTES) {
    throw new WriteNotAppliedError(
      `Gmail${operation === undefined ? '' : ` ${operation}`}: the message is ${bytes} bytes and the module sends at most ${GMAIL_MAX_MESSAGE_BYTES} bytes (Google's 25 MB, counted on the message as sent, files base64 encoded) in one message, so nothing was sent`,
    );
  }
}
