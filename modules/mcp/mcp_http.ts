// The client side of MCP's streamable HTTP transport, for the four things this
// module does with a server: open a session (initialize), list its tools, call
// one, and close. Each request is a JSON-RPC message POSTed to the server's URL;
// the server answers as one JSON body or as an event stream whose last event is
// the answer. What the module never uses is not here: requests from the server,
// the standing GET stream, resuming a stream, OAuth (the host signs the request
// in) and the stdio transport.
//
// A server is not trusted to behave. Everything it sends is checked where it
// comes in, and each request is bounded in bytes and in time.

/** The most a server's answer may be, in bytes (the size the platform already holds for one value). */
export const MCP_MAX_ANSWER_BYTES = 4 * 1024 * 1024;
/** The longest one request may take to be answered. */
export const MCP_REQUEST_TIMEOUT_MS = 60_000;

const LATEST_PROTOCOL_VERSION = '2025-11-25';
const SUPPORTED_PROTOCOL_VERSIONS = [LATEST_PROTOCOL_VERSION, '2025-06-18', '2025-03-26', '2024-11-05', '2024-10-07'];
const MAX_REDIRECTS = 5;
/** How much of a refused request's body goes into the error. */
const EXCERPT_CHARS = 300;
/** How much of a refused request's body is read at all. */
const EXCERPT_BYTES = 4096;

/** What a server did wrong or refused, in words; `status` is the HTTP status when it was one. */
export class McpHttpError extends Error {
  constructor(
    message: string,
    readonly status?: number,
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
  /** Default `MCP_MAX_ANSWER_BYTES`. */
  maxAnswerBytes?: number;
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

/** The data of each complete event in the text pushed so far (WHATWG server-sent events). */
class EventParser {
  private buffer = '';
  private event = '';
  private data: string[] = [];
  /** Where the next search for a line end starts: what is before it has none. */
  private scanned = 0;

  push(text: string): Array<{ event: string; data: string }> {
    this.buffer += text;
    const events: Array<{ event: string; data: string }> = [];
    for (;;) {
      const end = this.lineEnd();
      if (end < 0) {
        this.scanned = this.buffer.length;
        break;
      }
      // A trailing CR may be the first half of a CRLF the next chunk completes.
      if (this.buffer[end] === '\r' && end + 1 === this.buffer.length) {
        this.scanned = end;
        break;
      }
      const ends = this.buffer[end] === '\r' && this.buffer[end + 1] === '\n' ? 2 : 1;
      const line = this.buffer.slice(0, end);
      this.buffer = this.buffer.slice(end + ends);
      this.scanned = 0;
      if (line === '') {
        if (this.data.length > 0) events.push({ event: this.event, data: this.data.join('\n') });
        this.event = '';
        this.data = [];
      } else if (!line.startsWith(':')) {
        const colon = line.indexOf(':');
        const field = colon < 0 ? line : line.slice(0, colon);
        const raw = colon < 0 ? '' : line.slice(colon + 1);
        const value = raw.startsWith(' ') ? raw.slice(1) : raw;
        if (field === 'event') this.event = value;
        else if (field === 'data') this.data.push(value);
      }
    }
    return events;
  }

  private lineEnd(): number {
    for (let i = this.scanned; i < this.buffer.length; i++) {
      const c = this.buffer.charCodeAt(i);
      if (c === 10 || c === 13) return i;
    }
    return -1;
  }
}

function tooLarge(max: number): McpHttpError {
  return new McpHttpError(`the server’s answer is larger than the ${max} bytes this client reads`);
}

/** The first `limit` bytes of a body, as text; the rest is not read. */
async function excerptOf(response: Response, limit: number): Promise<string> {
  const reader = response.body?.getReader();
  if (reader === undefined) return '';
  const decoder = new TextDecoder();
  let text = '';
  let read = 0;
  try {
    while (read < limit) {
      const { value, done } = await reader.read();
      if (done) break;
      read += value.byteLength;
      text += decoder.decode(value, { stream: true });
    }
  } catch {
    // The excerpt only adds to an error already being raised.
  } finally {
    await reader.cancel().catch(() => undefined);
  }
  return text;
}

export class McpHttpClient {
  private sessionId: string | undefined;
  private protocolVersion: string | undefined;
  private nextId = 0;
  private readonly timeoutMs: number;
  private readonly maxAnswerBytes: number;

  constructor(private readonly options: McpHttpOptions) {
    this.timeoutMs = options.timeoutMs ?? MCP_REQUEST_TIMEOUT_MS;
    this.maxAnswerBytes = options.maxAnswerBytes ?? MCP_MAX_ANSWER_BYTES;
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
    return this.within(method, async (signal) => {
      const response = await this.send({ jsonrpc: '2.0', id, method, params }, signal);
      const type = mediaType(response.headers.get('content-type'));
      if (type === 'text/event-stream') return this.answerFromStream(response, { id, method });
      if (type === 'application/json') return this.answerFromJson(response, { id, method });
      await response.body?.cancel();
      throw new McpHttpError(`the server answered with ${type === '' ? 'no content type' : type}, not JSON or an event stream`);
    });
  }

  private async notify(method: string): Promise<void> {
    await this.within(method, async (signal) => {
      const response = await this.send({ jsonrpc: '2.0', method }, signal);
      await response.body?.cancel();
    });
  }

  /** Runs one exchange within the time limit, whether or not the fetch honours the abort. */
  private async within<T>(method: string, work: (signal: AbortSignal) => Promise<T>): Promise<T> {
    const controller = new AbortController();
    let timer: ReturnType<typeof setTimeout> | undefined;
    const expired = new Promise<never>((_, reject) => {
      timer = setTimeout(() => {
        controller.abort();
        reject(new McpHttpError(`the server did not answer ${method} within ${this.timeoutMs} ms`));
      }, this.timeoutMs);
    });
    try {
      return await Promise.race([work(controller.signal), expired]);
    } finally {
      clearTimeout(timer);
      // An answer that came with its stream still open: let the stream go.
      controller.abort();
    }
  }

  /** One POST that succeeded (a 2xx); a refusal is an error naming the status. */
  private async send(message: Record<string, unknown>, signal: AbortSignal): Promise<Response> {
    // Headers folds names that differ only in case into one entry. Order of
    // precedence: the caller's headers beat the session and protocol version,
    // and this client's own content type and accept beat the caller's.
    const named = new Headers();
    if (this.sessionId !== undefined) named.set('mcp-session-id', this.sessionId);
    if (this.protocolVersion !== undefined) named.set('mcp-protocol-version', this.protocolVersion);
    for (const [name, value] of Object.entries(this.options.headers)) named.set(name, value);
    named.set('content-type', 'application/json');
    named.set('accept', 'application/json, text/event-stream');
    const headers: Record<string, string> = {};
    named.forEach((value, name) => {
      headers[name] = value;
    });
    const response = await this.post(this.options.url, { method: 'POST', headers, body: JSON.stringify(message), signal });
    const session = response.headers.get('mcp-session-id');
    if (session !== null && session !== '') this.sessionId = session;
    if (response.ok) return response;
    const excerpt = (await excerptOf(response, EXCERPT_BYTES)).trim().slice(0, EXCERPT_CHARS);
    const redirect = redirectTarget(response, this.options.url);
    const note =
      redirect !== undefined
        ? ` (redirect to ${redirect.origin}${redirect.pathname} not followed)`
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
      if (target === undefined || !keepsRequest || followed === MAX_REDIRECTS || target.origin !== new URL(current).origin || target.username !== '' || target.password !== '') {
        return response;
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
    const reader = response.body?.getReader();
    const decoder = new TextDecoder();
    let text = '';
    let read = 0;
    while (reader !== undefined) {
      const { value, done } = await reader.read();
      if (done) break;
      read += value.byteLength;
      if (read > this.maxAnswerBytes) {
        await reader.cancel();
        throw tooLarge(this.maxAnswerBytes);
      }
      text += decoder.decode(value, { stream: true });
    }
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
    const reader = response.body?.getReader();
    if (reader === undefined) throw new McpHttpError(`the server ended its event stream without answering ${request.method}`);
    const decoder = new TextDecoder();
    const parser = new EventParser();
    let read = 0;
    try {
      for (;;) {
        const { value, done } = await reader.read();
        if (done) break;
        read += value.byteLength;
        if (read > this.maxAnswerBytes) throw tooLarge(this.maxAnswerBytes);
        for (const event of parser.push(decoder.decode(value, { stream: true }))) {
          // An event with no data is a priming or keep-alive event, and one that
          // is not JSON is not an answer: neither ends the wait for the answer.
          if ((event.event !== '' && event.event !== 'message') || event.data === '') continue;
          let message: unknown;
          try {
            message = JSON.parse(event.data);
          } catch {
            continue;
          }
          const found = answerIn(message, request);
          if (found !== undefined) return found.result;
        }
      }
    } finally {
      await reader.cancel().catch(() => undefined);
    }
    throw new McpHttpError(`the server ended its event stream without answering ${request.method}`);
  }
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
 *  or nothing when it is a message to ignore (a notification, a request from
 *  the server, which this client never answers). */
function answerIn(message: unknown, request: { id: number; method: string }): { result: unknown } | undefined {
  if (!isRecord(message)) throw new McpHttpError('the server’s answer is not a JSON-RPC response');
  if (typeof message.method === 'string') return undefined;
  if (!('result' in message) && !('error' in message)) throw new McpHttpError('the server’s answer is not a JSON-RPC response');
  if (message.id !== request.id) {
    throw new McpHttpError(`the server answered request ${String(message.id)}, not ${request.method} (request ${request.id})`);
  }
  if ('error' in message) {
    const error = message.error;
    const code = isRecord(error) && typeof error.code === 'number' ? error.code : 'unknown';
    const text = isRecord(error) && typeof error.message === 'string' ? error.message : 'no message';
    throw new McpHttpError(`MCP error ${code}: ${text}`);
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
