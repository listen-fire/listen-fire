// The client side of MCP's streamable HTTP transport, for the four things this
// module does with a server: open a session (initialize), list its tools, call
// one, and close. Each request is a JSON-RPC message POSTed to the server's URL;
// the server answers as one JSON body or as an event stream whose last event is
// the answer. What the module never uses is not here: requests from the server,
// the standing GET stream, resuming a stream, OAuth (the host signs the request
// in) and the stdio transport.
//
// A server a person connected is trusted, but it may be broken, slow or cut
// off. What it sends is checked where it comes in for shape, and each request
// is bounded in bytes and in time.
//
// The same code runs in a WebAssembly component, whose fetch answers a body as
// an async iterable with no reader, whose TextDecoder decodes a whole input at
// a time, and which has no Headers and no AbortController: so a body is read
// as chunks of bytes, text is decoded a whole line or a whole body at a time,
// and headers are folded here.

/** The most a server's answer may be, in bytes (the size the platform already holds for one value). */
export const MCP_MAX_ANSWER_BYTES = 4 * 1024 * 1024;
/** The most one event of an event stream may be, in bytes: the answer's own
 *  bound, so an answer may be as large in an event as in a JSON body. */
export const MCP_MAX_EVENT_BYTES = MCP_MAX_ANSWER_BYTES;
/** The longest one request may take to be answered. */
export const MCP_REQUEST_TIMEOUT_MS = 60_000;

const LATEST_PROTOCOL_VERSION = '2025-11-25';
const SUPPORTED_PROTOCOL_VERSIONS = [LATEST_PROTOCOL_VERSION, '2025-06-18', '2025-03-26', '2024-11-05', '2024-10-07'];
/** How many redirects of one request are followed. */
export const MCP_MAX_REDIRECTS = 5;
/** How much of a refused request's body goes into the error. */
const EXCERPT_CHARS = 300;
/** How much of a refused request's body is read at all. */
const EXCERPT_BYTES = 4096;

/** What a server did wrong or refused, in words; `status` is the HTTP status when it was one. */
export class McpHttpError extends Error {
  constructor(
    message: string,
    /** The HTTP status, when the server answered with one. */
    readonly status?: number,
    /** The JSON-RPC error code, when the server answered with one. */
    readonly rpcCode?: number,
  ) {
    super(message);
    this.name = 'McpHttpError';
  }
}

export interface McpHttpOptions {
  url: string;
  /** Sent with every request: how to sign in. */
  headers: Record<string, string>;
  /** The fetch every request goes through: the host's, for the call. */
  fetch: typeof globalThis.fetch;
  /** Default `MCP_REQUEST_TIMEOUT_MS`. */
  timeoutMs?: number;
  /** Default `MCP_MAX_ANSWER_BYTES`: a JSON body, or a whole event stream. */
  maxAnswerBytes?: number;
  /** Default `MCP_MAX_EVENT_BYTES`: one event of an event stream. */
  maxEventBytes?: number;
  /** Default `MCP_MAX_REDIRECTS`. */
  maxRedirects?: number;
}

export interface McpListedTools {
  tools: Array<{ name: string; description?: string; inputSchema: unknown; outputSchema?: unknown; annotations?: { readOnlyHint?: boolean; destructiveHint?: boolean } }>;
  nextCursor?: string;
}

export interface McpToolResult {
  content?: Array<Record<string, unknown>>;
  structuredContent?: unknown;
  isError?: boolean;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function mediaType(contentType: string | null): string {
  return (contentType ?? '').split(';')[0]?.trim().toLowerCase() ?? '';
}

/** The data of each complete event in the bytes pushed so far (WHATWG
 *  server-sent events). It splits bytes into lines and decodes each line
 *  whole: a line end is one byte that is never part of a longer UTF-8
 *  character, so a character split across chunks is never decoded in halves. */
class EventParser {
  private buffer = new Uint8Array(1024);
  /** The bytes held are `buffer[start, end)`. */
  private start = 0;
  private end = 0;
  /** Where the next search for a line end starts: what is before it has none. */
  private scanned = 0;
  private event = '';
  private data: string[] = [];
  /** The bytes of the event being read: its lines so far, ends included. */
  private eventBytes = 0;
  private readonly decoder = new TextDecoder();

  constructor(private readonly maxEventBytes: number) {}

  push(chunk: Uint8Array): Array<{ event: string; data: string }> {
    this.hold(chunk);
    const events: Array<{ event: string; data: string }> = [];
    for (;;) {
      const at = this.lineEnd();
      if (at < 0) {
        this.scanned = this.end;
        break;
      }
      // A trailing CR may be the first half of a CRLF the next chunk completes.
      if (this.buffer[at] === 13 && at + 1 === this.end) {
        this.scanned = at;
        break;
      }
      const ends = this.buffer[at] === 13 && this.buffer[at + 1] === 10 ? 2 : 1;
      this.eventBytes += at + ends - this.start;
      this.bound(0);
      const line = this.decoder.decode(this.buffer.subarray(this.start, at));
      this.start = at + ends;
      this.scanned = this.start;
      if (line === '') {
        if (this.data.length > 0) events.push({ event: this.event, data: this.data.join('\n') });
        this.event = '';
        this.data = [];
        this.eventBytes = 0;
      } else if (!line.startsWith(':')) {
        const colon = line.indexOf(':');
        const field = colon < 0 ? line : line.slice(0, colon);
        const raw = colon < 0 ? '' : line.slice(colon + 1);
        const value = raw.startsWith(' ') ? raw.slice(1) : raw;
        if (field === 'event') this.event = value;
        else if (field === 'data') this.data.push(value);
      }
    }
    // A line not yet ended counts too: a server must not grow one without end.
    this.bound(this.end - this.start);
    return events;
  }

  private bound(unended: number): void {
    if (this.eventBytes + unended > this.maxEventBytes) {
      throw new McpHttpError(`an event in the server’s event stream is larger than the ${this.maxEventBytes} bytes this client reads in one event (raise the setting event_bytes)`);
    }
  }

  private hold(chunk: Uint8Array): void {
    if (this.end + chunk.length > this.buffer.length) {
      const held = this.end - this.start;
      if (held + chunk.length > this.buffer.length) {
        const grown = new Uint8Array(Math.max(this.buffer.length * 2, held + chunk.length));
        grown.set(this.buffer.subarray(this.start, this.end));
        this.buffer = grown;
      } else {
        this.buffer.copyWithin(0, this.start, this.end);
      }
      this.scanned -= this.start;
      this.end = held;
      this.start = 0;
    }
    this.buffer.set(chunk, this.end);
    this.end += chunk.length;
  }

  private lineEnd(): number {
    for (let i = this.scanned; i < this.end; i++) {
      const c = this.buffer[i];
      if (c === 10 || c === 13) return i;
    }
    return -1;
  }
}

/** A body's chunks, from the async iterable a component's fetch answers with
 *  or a web stream's reader. Leaving the loop early lets the body go. A body
 *  that breaks off while it is read fails as `brokeOff` says. */
async function* chunksOf(body: ReadableStream<Uint8Array> | null, brokeOff: string): AsyncGenerator<Uint8Array> {
  if (body === null) return;
  try {
    if (isAsyncIterable(body)) {
      for await (const chunk of body) yield bytesOf(chunk);
      return;
    }
    const reader = body.getReader();
    try {
      for (;;) {
        const { value, done } = await reader.read();
        if (done) return;
        yield bytesOf(value);
      }
    } finally {
      await reader.cancel().catch(() => undefined);
    }
  } catch (error) {
    // What the loop over the chunks throws ends this generator by `return`, so
    // what is caught here came from reading the body.
    if (error instanceof McpHttpError) throw error;
    throw new McpHttpError(`${brokeOff}: ${reasonOf(error)}`);
  }
}

/** An error's message, with its cause's: Node's fetch says `terminated`, and why in the cause. */
function reasonOf(error: unknown): string {
  if (!(error instanceof Error)) return String(error);
  return error.cause instanceof Error && error.cause.message !== '' ? `${error.message} (${error.cause.message})` : error.message;
}

function isAsyncIterable(value: unknown): value is AsyncIterable<unknown> {
  return typeof value === 'object' && value !== null && typeof Reflect.get(value, Symbol.asyncIterator) === 'function';
}

function bytesOf(chunk: unknown): Uint8Array {
  if (chunk instanceof Uint8Array) return chunk;
  throw new McpHttpError('the server’s answer arrived as something other than bytes');
}

function joined(chunks: Uint8Array[]): Uint8Array {
  const whole = new Uint8Array(chunks.reduce((total, chunk) => total + chunk.length, 0));
  let at = 0;
  for (const chunk of chunks) {
    whole.set(chunk, at);
    at += chunk.length;
  }
  return whole;
}

function tooLarge(max: number): McpHttpError {
  return new McpHttpError(`the server’s answer is larger than the ${max} bytes this client reads (raise the setting answer_bytes)`);
}

/** About the first `limit` bytes of a body, as text; the rest is not read. */
async function excerptOf(response: Response, limit: number): Promise<string> {
  const chunks: Uint8Array[] = [];
  let read = 0;
  try {
    for await (const chunk of chunksOf(response.body, 'the server’s refusal broke off')) {
      chunks.push(chunk);
      read += chunk.length;
      if (read >= limit) break;
    }
  } catch {
    // The excerpt only adds to an error already being raised.
  }
  return new TextDecoder().decode(joined(chunks));
}

export class McpHttpClient {
  private sessionId: string | undefined;
  private protocolVersion: string | undefined;
  private nextId = 0;
  private readonly timeoutMs: number;
  private readonly maxAnswerBytes: number;
  private readonly maxEventBytes: number;
  private readonly maxRedirects: number;

  constructor(private readonly options: McpHttpOptions) {
    this.timeoutMs = options.timeoutMs ?? MCP_REQUEST_TIMEOUT_MS;
    this.maxAnswerBytes = options.maxAnswerBytes ?? MCP_MAX_ANSWER_BYTES;
    this.maxEventBytes = options.maxEventBytes ?? MCP_MAX_EVENT_BYTES;
    this.maxRedirects = options.maxRedirects ?? MCP_MAX_REDIRECTS;
  }

  /** initialize, then the notification that says it is done. */
  async connect(): Promise<void> {
    const answer = await this.request('initialize', { protocolVersion: LATEST_PROTOCOL_VERSION, capabilities: {}, clientInfo: { name: 'listen-fire', version: '1' } });
    const version = isRecord(answer) ? answer.protocolVersion : undefined;
    if (typeof version !== 'string') throw new McpHttpError('the server’s initialize answer names no protocol version');
    if (!SUPPORTED_PROTOCOL_VERSIONS.includes(version)) throw new McpHttpError(`the server’s protocol version is not supported: ${version}`);
    this.protocolVersion = version;
    await this.notify('notifications/initialized');
  }

  async listTools(cursor?: string): Promise<McpListedTools> {
    const answer = await this.request('tools/list', cursor === undefined ? {} : { cursor });
    const tools = isRecord(answer) ? answer.tools : undefined;
    if (!Array.isArray(tools) || !tools.every((t) => isRecord(t) && typeof t.name === 'string')) {
      throw new McpHttpError('the server’s tools/list answer has no list of tools');
    }
    const nextCursor = isRecord(answer) && typeof answer.nextCursor === 'string' ? answer.nextCursor : undefined;
    return { tools: tools.map(toolOf), ...(nextCursor === undefined ? {} : { nextCursor }) };
  }

  async callTool(name: string, args: Record<string, unknown>): Promise<McpToolResult> {
    const answer = await this.request('tools/call', { name, arguments: args });
    if (!isRecord(answer)) throw new McpHttpError('the server’s tools/call answer is not an object');
    const { content, structuredContent, isError } = answer;
    if (content !== undefined && !(Array.isArray(content) && content.every(isRecord))) {
      throw new McpHttpError('the server’s tools/call answer has a content that is not a list of parts');
    }
    if (isError !== undefined && typeof isError !== 'boolean') throw new McpHttpError('the server’s tools/call answer has an isError that is not true or false');
    return {
      ...(content === undefined ? {} : { content }),
      ...(structuredContent === undefined ? {} : { structuredContent }),
      ...(isError === undefined ? {} : { isError }),
    };
  }

  /** Nothing is sent: a server drops an idle session on its own, and a DELETE
   *  would be one more request through a fetch that may have ended with its call. */
  async close(): Promise<void> {
    this.sessionId = undefined;
  }

  private async request(method: string, params: Record<string, unknown>): Promise<unknown> {
    const id = ++this.nextId;
    return this.within(method, async (exchange) => {
      const response = await this.send({ jsonrpc: '2.0', id, method, params }, exchange);
      const type = mediaType(response.headers.get('content-type'));
      if (type === 'text/event-stream') return this.answerFromStream(response, { id, method });
      if (type === 'application/json') return this.answerFromJson(response, { id, method });
      await response.body?.cancel();
      throw new McpHttpError(`the server answered with ${type === '' ? 'no content type' : type}, not JSON or an event stream`);
    });
  }

  private async notify(method: string): Promise<void> {
    await this.within(method, async (exchange) => {
      const response = await this.send({ jsonrpc: '2.0', method }, exchange);
      await response.body?.cancel();
    });
  }

  /** Runs one exchange within the time limit, whether or not the fetch honours
   *  the abort; a component's fetch has none, so at the limit the body of the
   *  answer, if one came, is let go too. */
  private async within<T>(method: string, work: (exchange: Exchange) => Promise<T>): Promise<T> {
    const controller = typeof AbortController === 'function' ? new AbortController() : undefined;
    let answered: Response | undefined;
    const exchange: Exchange = { signal: controller?.signal, answered: (response) => void (answered = response) };
    let timer: ReturnType<typeof setTimeout> | undefined;
    const expired = new Promise<never>((_, reject) => {
      timer = setTimeout(() => {
        controller?.abort();
        void answered?.body?.cancel().catch(() => undefined);
        // No answer at all by now: in a component that is also what a stream left open after its result looks like, since the host's fetch answers only once the body is whole (or its first megabyte).
        const hint = answered === undefined ? '; a server that answers with an event stream must end the stream after the result' : '';
        reject(new McpHttpError(`the server did not answer ${method} within ${this.timeoutMs} ms${hint} (raise the setting request_timeout_ms)`));
      }, this.timeoutMs);
    });
    try {
      return await Promise.race([work(exchange), expired]);
    } finally {
      clearTimeout(timer);
      // An answer that came with its stream still open: let the stream go.
      controller?.abort();
    }
  }

  /** One POST that succeeded (a 2xx); a refusal is an error naming the status. */
  private async send(message: Record<string, unknown>, exchange: Exchange): Promise<Response> {
    // Names are folded to lower case, so two that differ only in case are one
    // entry. Order of precedence: the caller's headers beat the session and
    // protocol version, and this client's own content type and accept beat the
    // caller's.
    const headers: Record<string, string> = {};
    const set = (name: string, value: string): void => {
      headers[name.toLowerCase()] = value;
    };
    if (this.sessionId !== undefined) set('mcp-session-id', this.sessionId);
    if (this.protocolVersion !== undefined) set('mcp-protocol-version', this.protocolVersion);
    for (const [name, value] of Object.entries(this.options.headers)) set(name, value);
    set('content-type', 'application/json');
    set('accept', 'application/json, text/event-stream');
    const response = await this.post(this.options.url, { method: 'POST', headers, body: JSON.stringify(message), ...(exchange.signal === undefined ? {} : { signal: exchange.signal }) });
    exchange.answered(response);
    const session = response.headers.get('mcp-session-id');
    if (session !== null && session !== '') this.sessionId = session;
    if (response.ok) return response;
    const excerpt = (await excerptOf(response, EXCERPT_BYTES)).trim().slice(0, EXCERPT_CHARS);
    const redirect = redirectTarget(response, this.options.url);
    const note =
      redirect !== undefined
        ? // The origin only: a redirect within the server's own address (a trailing slash) repeats the credential's path, which may hold a key.
          ` (redirect to ${redirect.origin} not followed)`
        : response.status === 404 && this.sessionId !== undefined
          ? ` (the session ${this.sessionId} is unknown to it)`
          : '';
    throw new McpHttpError(`HTTP ${response.status} from the server${note}${excerpt === '' ? '' : `: ${excerpt}`}`, response.status);
  }

  /** The fetch, following a redirect only within the origin and only where the
   *  method and body survive it (307, 308): a sign-in header must not follow a
   *  redirect to another origin, and a 301 to 303 would turn the POST into a GET. */
  private async post(url: string, init: RequestInit): Promise<Response> {
    let current = url;
    for (let followed = 0; ; followed++) {
      const response = await this.options.fetch(current, { ...init, redirect: 'manual' });
      const target = redirectTarget(response, current);
      const keepsRequest = response.status === 307 || response.status === 308;
      if (target === undefined || !keepsRequest || target.origin !== new URL(current).origin || target.username !== '' || target.password !== '') {
        return response;
      }
      if (followed === this.maxRedirects) {
        await response.body?.cancel();
        throw new McpHttpError(`the server redirected the request ${followed + 1} times; this client follows ${this.maxRedirects} (raise the setting redirects)`);
      }
      await response.body?.cancel();
      current = target.href;
    }
  }

  private async answerFromJson(response: Response, request: { id: number; method: string }): Promise<unknown> {
    const length = Number(response.headers.get('content-length'));
    if (Number.isFinite(length) && length > this.maxAnswerBytes) {
      await response.body?.cancel();
      throw tooLarge(this.maxAnswerBytes);
    }
    const chunks: Uint8Array[] = [];
    let read = 0;
    for await (const chunk of chunksOf(response.body, `the server’s answer to ${request.method} broke off`)) {
      read += chunk.length;
      if (read > this.maxAnswerBytes) throw tooLarge(this.maxAnswerBytes);
      chunks.push(chunk);
    }
    const text = new TextDecoder().decode(joined(chunks));
    let body: unknown;
    try {
      body = JSON.parse(text);
    } catch {
      throw new McpHttpError(`the server’s answer is not JSON: ${text.slice(0, EXCERPT_CHARS)}`);
    }
    for (const message of Array.isArray(body) ? body : [body]) {
      const found = answerIn(message, request);
      if (found !== undefined) return found.result;
    }
    throw new McpHttpError(`the server’s answer to ${request.method} holds no response to it`);
  }

  private async answerFromStream(response: Response, request: { id: number; method: string }): Promise<unknown> {
    const parser = new EventParser(this.maxEventBytes);
    let read = 0;
    let unreadable = 0;
    for await (const chunk of chunksOf(response.body, `the server’s event stream broke off before it answered ${request.method}`)) {
      read += chunk.length;
      if (read > this.maxAnswerBytes) throw tooLarge(this.maxAnswerBytes);
      for (const event of parser.push(chunk)) {
        // An event with no data is a priming or keep-alive event, and one that
        // is not JSON is not an answer: neither ends the wait for the answer.
        if ((event.event !== '' && event.event !== 'message') || event.data === '') continue;
        let message: unknown;
        try {
          message = JSON.parse(event.data);
        } catch {
          // Also what a JSON nested too deeply for the parser looks like: said at the end, so the missing answer is not a mystery.
          unreadable++;
          continue;
        }
        const found = answerIn(message, request);
        if (found !== undefined) return found.result;
      }
    }
    const skipped = unreadable === 0 ? '' : ` (${unreadable} ${unreadable === 1 ? 'event' : 'events'} could not be read as JSON)`;
    throw new McpHttpError(`the server ended its event stream without answering ${request.method}${skipped}`);
  }
}

/** One exchange's abort signal, when the platform has one, and where the
 *  answer is told, so the time limit can let its body go. */
interface Exchange {
  signal: AbortSignal | undefined;
  answered(response: Response): void;
}

function toolOf(tool: unknown): McpListedTools['tools'][number] {
  if (!isRecord(tool) || typeof tool.name !== 'string') throw new McpHttpError('the server’s tools/list answer has no list of tools');
  const annotations = isRecord(tool.annotations) ? tool.annotations : undefined;
  return {
    name: tool.name,
    ...(typeof tool.description === 'string' ? { description: tool.description } : {}),
    inputSchema: tool.inputSchema,
    ...(tool.outputSchema === undefined ? {} : { outputSchema: tool.outputSchema }),
    ...(annotations === undefined
      ? {}
      : {
          annotations: {
            ...(typeof annotations.readOnlyHint === 'boolean' ? { readOnlyHint: annotations.readOnlyHint } : {}),
            ...(typeof annotations.destructiveHint === 'boolean' ? { destructiveHint: annotations.destructiveHint } : {}),
          },
        }),
  };
}

/** What a JSON-RPC message says to this request: its result, a refusal thrown,
 *  or nothing when it is a message to read past (a notification, or a ping).
 *  A request from the server is never answered: this client declares no
 *  capability a server may ask for, and a server that waits for an answer
 *  would hold the request until the time limit, so it fails it at once. */
function answerIn(message: unknown, request: { id: number; method: string }): { result: unknown } | undefined {
  if (!isRecord(message)) throw new McpHttpError('the server’s answer is not a JSON-RPC response');
  if (typeof message.method === 'string') {
    if (!('id' in message) || message.method === 'ping') return undefined;
    throw new McpHttpError(`the server asked this client for ${message.method} while answering ${request.method}, which this module does not speak`);
  }
  if (!('result' in message) && !('error' in message)) throw new McpHttpError('the server’s answer is not a JSON-RPC response');
  if (message.id !== request.id) {
    throw new McpHttpError(`the server answered request ${String(message.id)}, not ${request.method} (request ${request.id})`);
  }
  if ('error' in message) {
    const error = message.error;
    const code = isRecord(error) && typeof error.code === 'number' ? error.code : 'unknown';
    const text = isRecord(error) && typeof error.message === 'string' ? error.message : 'no message';
    throw new McpHttpError(`MCP error ${code}: ${text}`, undefined, typeof code === 'number' ? code : undefined);
  }
  return { result: message.result };
}

function redirectTarget(response: Response, from: string): URL | undefined {
  if (![301, 302, 303, 307, 308].includes(response.status)) return undefined;
  const location = response.headers.get('location');
  if (location === null) return undefined;
  try {
    return new URL(location, from);
  } catch {
    return undefined;
  }
}
