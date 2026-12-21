// One MCP server, reached as one connection: the server's URL and how to sign
// in come from the connection's credential, never from the install, so two
// connections of this module reach two servers. Streamable HTTP only: a
// connection never starts a local process.

import type { CredentialFields } from 'module-kit/define';
import type { StreamingRequestInit } from 'module-kit/request_body';
import { RetriesExhaustedError, neverConnected, retryingFetch, type AttemptFailure, type RetryFetchOptions, type RetryNote } from 'module-kit/retry_fetch';
import { WriteMayHaveAppliedError, WriteNotAppliedError } from 'module-kit/write_outcome';

import { McpHttpClient, McpHttpError } from './mcp_http';
import { rememberListing, rememberedListing } from './listing_cache';
import { changesSince, isReadOnly, usableTools, type McpCallResult, type McpTool } from './tools';
import { attemptReach, writeFailure, writeOutcomeOf, type Reach } from './write_failure';

export type { RetryNote };

/** The two credentials a connection may name. */
export const OAUTH_CREDENTIAL = 'mcp';
export const TOKEN_CREDENTIAL = 'mcp_token';

/** Where a connection reaches its server, and the header it signs in with. */
export interface ServerAddress {
  url: string;
  /** Scheme, host and port of `url`: what every text names the server by, since a path or query may hold a key. */
  origin: string;
  header: { name: string; value: string };
}

/** The server and sign-in a credential holds: a token credential's `token`,
 *  sent as `Authorization: Bearer <token>` or, with `header`, as that header
 *  holding the token as written; an OAuth one's access token, as a bearer. */
export function addressOf(credential: string, fields: CredentialFields): ServerAddress {
  const url = fields.url?.trim() ?? '';
  if (url === '') throw new Error(`MCP: the credential holds no server url. Add it: listen-fire credential update <name>.`);
  // What was typed is never repeated: a path or query may hold a key.
  let parsed: URL;
  try {
    parsed = new URL(url);
    if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') throw new Error('not http(s)');
  } catch {
    throw new Error('MCP: the credential\'s server url is not an http(s) URL; a connection reaches its server over streamable HTTP only.');
  }
  // Refused here, before any fetch: a library's error for such an address repeats it whole.
  if (parsed.username !== '' || parsed.password !== '') {
    throw new Error(`MCP: the credential's url field holds an address (${parsed.origin}) with a user name or password; an address with a user name or password is not used. Sign in with the token field instead.`);
  }
  const origin = parsed.origin;
  if (credential === TOKEN_CREDENTIAL) {
    const token = fields.token ?? '';
    if (token === '') throw new Error('MCP: the credential holds no token.');
    const header = fields.header?.trim() ?? '';
    return { url, origin, header: header === '' ? { name: 'authorization', value: `Bearer ${token}` } : { name: header, value: token } };
  }
  const token = fields.access_token ?? '';
  if (token === '') throw new Error('MCP: the credential holds no access token. Sign in again: listen-fire credential update <name>.');
  return { url, origin, header: { name: 'authorization', value: `Bearer ${token}` } };
}

/** The most pages of tools one listing reads, and the most tools it keeps: a
 *  server that pages without end must not grow the list without end. */
export const MAX_TOOL_PAGES = 100;
export const MAX_TOOLS = 10_000;
/** The most bytes (as JSON) one listing of tools may total, whatever its pages: the answer bound is for one page alone. */
export const MAX_LISTING_BYTES = 16 * 1024 * 1024;
/** The most bytes of tool listings kept between calls, process wide. */
export const MAX_KEPT_LISTING_BYTES = 32 * 1024 * 1024;

function isToolCall(init: StreamingRequestInit | undefined): boolean {
  if (typeof init?.body !== 'string') return false;
  try {
    const message: unknown = JSON.parse(init.body);
    return typeof message === 'object' && message !== null && Reflect.get(message, 'method') === 'tools/call';
  } catch {
    return false;
  }
}

/** Whether a failed request may be sent again. initialize, tools/list and a
 *  read-only tool's call can be, whatever failed; a call to a tool that
 *  changes things only when the attempt provably did not reach the work: the
 *  server answered 429 (not processed, slow down) or the connection was never
 *  made. A 503 is not one, Retry-After or not: a gateway may have passed the
 *  call on before answering it (the kit's rule since e228da3). */
function mayResend(failure: AttemptFailure, init: StreamingRequestInit | undefined, call: CallState): boolean {
  if (call.readOnly || !isToolCall(init)) return true;
  if (call.reach === 'may have reached') return false;
  if (failure.kind === 'network') return neverConnected(failure.error);
  return failure.status === 429;
}

/** The shortest path segment taken for a key: a word like `mcp` or `v1` is not one, and cutting it would garble the server's text. */
const KEY_SEGMENT_CHARS = 8;

const safeDecode = (text: string): string => {
  try {
    return decodeURIComponent(text);
  } catch {
    return text;
  }
};

/** What a server that echoes the request in a refusal would hand back that may
 *  hold a key: the sign-in's value and the token inside a bearer; the url's
 *  user name and password (addressOf refuses them, but an address can be built by hand); the url's
 *  path and query, whole, and their long segments and values. Longest first,
 *  so a whole is cut before a part of it. */
function secretsOf(address: ServerAddress): string[] {
  const value = address.header.value;
  const url = new URL(address.url);
  const path = url.pathname === '/' ? '' : url.pathname;
  const segments = path.split('/').filter((segment) => segment.length >= KEY_SEGMENT_CHARS);
  const values = [...url.searchParams.values()];
  const userInfo = [url.username, url.password].flatMap((part) => [part, safeDecode(part)]);
  const candidates = [value, value.replace(/^bearer\s+/i, ''), ...userInfo, `${path}${url.search}`, path, url.search, ...segments, ...values];
  return candidates.filter((secret) => secret.length >= 3).sort((a, b) => b.length - a.length);
}

/** What a failed exchange with the server says, the server's own words kept, and the sign-in left out of them. */
function failure(address: ServerAddress, error: unknown): Error {
  if (error instanceof McpHttpError && (error.status === 401 || error.status === 403)) {
    return new Error(`MCP server ${address.origin} refused the credential (HTTP ${error.status}). Reconnect the @lf/mcp credential.`);
  }
  // The kit words a write's failure for a write; here it is any request, so what is said is what failed under it.
  const said = error instanceof WriteNotAppliedError || error instanceof WriteMayHaveAppliedError ? (error.cause ?? error) : error;
  const message = secretsOf(address).reduce((text, secret) => text.split(secret).join('…'), said instanceof Error ? said.message : String(said));
  return new Error(`MCP server ${address.origin}: ${message}`, error instanceof RetriesExhaustedError ? { cause: error } : undefined);
}

/** What a session learns while it makes one tool call: the tool's kind, and how far the call got (set only by `handedOver`). */
interface CallState {
  readOnly: boolean;
  reach: Reach;
}

/** The host's fetch, telling `call` what each attempt of the tool call handed
 *  to it shows of the work: every attempt and every redirect passes here. An
 *  attempt still unanswered when the call fails shows nothing here; the
 *  classifier's cautious default covers it. */
function handedOver(fetch: typeof globalThis.fetch, call: CallState): typeof globalThis.fetch {
  const learn = (shown: Reach): void => {
    if (shown === 'may have reached' || call.reach === 'not sent') call.reach = shown;
  };
  return async (input, init) => {
    if (!isToolCall(init)) return fetch(input, init);
    learn('not processed');
    try {
      const response = await fetch(input, init);
      learn(attemptReach({ status: response.status }));
      return response;
    } catch (error) {
      learn(attemptReach({ error }));
      throw error;
    }
  };
}

/** A call that did not leave: the server, the tool or the program's arguments were refused first. */
export class McpNotSent extends Error {
  constructor(message: string, options?: { cause?: unknown }) {
    super(message, options);
    this.name = 'McpNotSent';
  }
}

/** The caller's own refusal of a call once it knows the tool: said as it words it. */
class Refused extends Error {}

/**
 * One adapter call's reach to its server, through the host's fetch for that
 * call (`ctx.fetch`: the limiter's door under listen-fire, the host's own client in
 * process). A session lives for the one exchange it opens for: the host's
 * fetch belongs to the call, so a session kept past it would send later
 * calls' requests through a fetch whose call has ended.
 */
export interface ConnectionOptions {
  /** The retry policy's numbers (attempts, delays, budget); the defaults of `retryingFetch`. */
  retry?: Pick<RetryFetchOptions, 'attempts' | 'baseDelayMs' | 'maxDelayMs' | 'budgetMs' | 'sleep' | 'now' | 'random'>;
  /** Told before each retry's wait. */
  onRetry?: (note: RetryNote) => void;
  /** Told what a person should read: a tool left out of the catalog. */
  onWarn?: (text: string) => void;
  /** The longest one request may take, the most bytes it may be answered with, and the most one event of an event stream may be; the defaults of `McpHttpClient`. */
  timeoutMs?: number;
  maxAnswerBytes?: number;
  maxEventBytes?: number;
  /** The redirects of one request followed, the pages of tools one listing reads, and the tools it keeps; the defaults of `McpHttpClient` and `MAX_TOOL_PAGES`, `MAX_TOOLS`. */
  maxRedirects?: number;
  maxToolPages?: number;
  maxTools?: number;
  /** The bytes one listing may total, and the bytes of listings kept; the defaults `MAX_LISTING_BYTES`, `MAX_KEPT_LISTING_BYTES`. */
  maxListingBytes?: number;
  maxKeptListingBytes?: number;
}

export class McpConnection {
  constructor(
    readonly address: ServerAddress,
    private readonly fetch: typeof globalThis.fetch,
    private readonly options: ConnectionOptions = {},
  ) {}

  /** One session: initialize, `work`, close. A session that makes a tool call
   *  tells `state` the tool's kind, and the host's fetch tells it how far the
   *  call got, so a failure of the call is reported by what it may have done,
   *  and a failure before it was handed to the host as a call not sent. */
  private async session<T>(work: (client: McpHttpClient, state: CallState) => Promise<T>, calling = false): Promise<T> {
    const state: CallState = { readOnly: false, reach: 'not sent' };
    const client = new McpHttpClient({
      url: this.address.url,
      headers: { [this.address.header.name]: this.address.header.value },
      fetch: retryingFetch(handedOver(this.fetch, state), {
        ...this.options.retry,
        mayRetry: (failure, init) => mayResend(failure, init, state),
        ...(this.options.onRetry === undefined ? {} : { onRetry: this.options.onRetry }),
      }),
      ...(this.options.timeoutMs === undefined ? {} : { timeoutMs: this.options.timeoutMs }),
      ...(this.options.maxAnswerBytes === undefined ? {} : { maxAnswerBytes: this.options.maxAnswerBytes }),
      ...(this.options.maxEventBytes === undefined ? {} : { maxEventBytes: this.options.maxEventBytes }),
      ...(this.options.maxRedirects === undefined ? {} : { maxRedirects: this.options.maxRedirects }),
    });
    try {
      await client.connect();
      return await work(client, state);
    } catch (error) {
      if (error instanceof Refused) throw new McpNotSent(error.message, { cause: error });
      const failed = failure(this.address, error);
      if (!calling) throw failed;
      // Not the error under it: the kit words every POST as a write, and a read's failure must carry no write verdict for the host to find.
      if (state.reach === 'not sent') throw new McpNotSent(failed.message);
      if (state.readOnly) throw failed;
      // Under it the words as said, not the kit's error: that one names the request's path, which may hold a key.
      throw writeFailure(failed.message, writeOutcomeOf(error, { reach: state.reach }), failed);
    } finally {
      await client.close().catch(() => undefined);
    }
  }

  /** The pages of tools the server lists, read until `name` is among them when one is given. */
  private async pages(client: McpHttpClient, name?: string): Promise<{ tools: McpTool[]; bytes: number }> {
    const all: McpTool[] = [];
    let bytes = 0;
    const mostBytes = this.options.maxListingBytes ?? MAX_LISTING_BYTES;
    const given = new Set<string>();
    const mostPages = this.options.maxToolPages ?? MAX_TOOL_PAGES;
    const mostTools = this.options.maxTools ?? MAX_TOOLS;
    let cursor: string | undefined;
    for (let pages = 1; ; pages++) {
      const page = await client.listTools(cursor);
      all.push(...page.tools);
      bytes += JSON.stringify(page.tools).length;
      if (bytes > mostBytes) throw new Error(`the server’s tool list is larger than the ${mostBytes} bytes one listing may hold (raise the setting listing_bytes)`);
      if (all.length > mostTools) throw new Error(`the server listed more than ${mostTools} tools (raise the setting tools_listed)`);
      cursor = page.nextCursor;
      if (cursor === undefined || (name !== undefined && page.tools.some((t) => t.name === name))) return { tools: all, bytes };
      if (given.has(cursor)) throw new Error('the server repeated a page cursor');
      given.add(cursor);
      if (pages === mostPages) throw new Error(`the server listed more than ${mostPages} pages of tools (raise the setting tool_pages)`);
    }
  }

  /** The server's tools, asked again: the start of each describe. */
  async listTools(): Promise<McpTool[]> {
    const { listing, bytes } = await this.session(async (client) => {
      const read = await this.pages(client);
      return { listing: usableTools(read.tools), bytes: read.bytes };
    });
    if (listing.leftOut !== undefined) this.options.onWarn?.(`@lf/mcp: ${listing.leftOut}`);
    rememberListing(this.address, listing.tools, { bytes, most: this.options.maxKeptListingBytes ?? MAX_KEPT_LISTING_BYTES });
    return listing.tools;
  }

  /** The tools last listed, listed now if none were. */
  async knownTools(): Promise<McpTool[]> {
    return rememberedListing(this.address) ?? this.listTools();
  }

  /**
   * One call, in one session: the tools are listed again there (up to the page
   * that holds this one) and the call is made only if the arguments still
   * match the tool as the server lists it now, by names and required ones
   * only. One more request per call, and never a stale list: what `check` saw
   * may be a long time ago. `check` may refuse the call knowing the tool. A
   * refused call (`isError`) is an answer, not a failure here. `make` works on
   * the answer inside the session, so what it throws is worded by what the call
   * may have done, like any failure of the call.
   */
  async call<Made = undefined>(
    name: string,
    args: Record<string, unknown>,
    check?: (tool: McpTool) => void,
    make?: (tool: McpTool, result: McpCallResult) => Made,
  ): Promise<{ tool: McpTool; result: McpCallResult; made: Made }> {
    return this.session(async (client, state) => {
      const tool = usableTools((await this.pages(client, name)).tools).tools.find((t) => t.name === name);
      if (tool === undefined) throw new Error(`the server no longer has a tool "${name}": its tools changed since the program was checked; run listen-fire check again.`);
      try {
        check?.(tool);
      } catch (error) {
        throw new Refused(error instanceof Error ? error.message : String(error));
      }
      const changed = changesSince(tool, args);
      if (changed !== undefined) throw new Error(`the tool "${name}" changed since the program was checked (${changed}); run listen-fire check again.`);
      state.readOnly = isReadOnly(tool);
      const result = await client.callTool(name, args);
      return { tool, result, made: make?.(tool, result) as Made };
    }, true);
  }
}
