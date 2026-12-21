// A fake Gemini API on this machine for the ocr module's tests, scripted as
// the models module's fake is (role-modules/models-gemini/__test__): it
// answers a script in order, then repeats its last answer, and keeps every
// request it saw. A reply is the JSON `generateContent` answers whole. It
// reads the file part of a request, so a test can say what the module sent.
// The tool tests (apps/cli) start it too, on a loopback port.

import http from 'node:http';

import { BEHAVIOUR_BACKOFF, type Transport } from '../gemini_read';

export type Scripted = { status: number; body: string; contentType?: string; headers?: Record<string, string>; hold?: Promise<void> };

export interface Seen {
  path: string;
  body: unknown;
  headers: http.IncomingHttpHeaders;
}

export interface Fake {
  url: string;
  seen: Seen[];
  close(): Promise<void>;
}

export interface Reply {
  text?: string;
  thought?: string;
  /** `undefined`: STOP; `null`: no finish reason. */
  finish?: string | null;
  finishMessage?: string;
  /** `undefined`: 100 in and 40 out; `null`: no counts. */
  usage?: { prompt: number; candidates: number; thoughts?: number; cached?: number } | null;
  blockReason?: string;
}

/** One reply as the vendor writes it whole. */
export function replyOf(reply: Reply): Scripted {
  const finish = reply.finish === undefined ? 'STOP' : reply.finish;
  const usage = reply.usage === undefined ? { prompt: 100, candidates: 40 } : reply.usage;
  const parts = [...(reply.thought !== undefined ? [{ thought: true, text: reply.thought }] : []), ...(reply.text !== undefined ? [{ text: reply.text }] : [])];
  const body = {
    ...(reply.blockReason !== undefined ? { promptFeedback: { blockReason: reply.blockReason } } : {}),
    candidates: reply.blockReason !== undefined ? undefined : [{ content: { role: 'model', parts }, ...(finish !== null ? { finishReason: finish } : {}), ...(reply.finishMessage !== undefined ? { finishMessage: reply.finishMessage } : {}), index: 0 }],
    ...(usage !== null
      ? {
          usageMetadata: {
            promptTokenCount: usage.prompt,
            candidatesTokenCount: usage.candidates,
            ...(usage.thoughts !== undefined ? { thoughtsTokenCount: usage.thoughts } : {}),
            ...(usage.cached !== undefined ? { cachedContentTokenCount: usage.cached } : {}),
            totalTokenCount: usage.prompt + usage.candidates + (usage.thoughts ?? 0),
          },
        }
      : {}),
    modelVersion: 'fake',
  };
  return { status: 200, body: JSON.stringify(body) };
}

/** The inline file a request carried, and the text beside it. */
export function filePartOf(seen: Seen): { mimeType: string; data: string; instruction: string } | undefined {
  const contents = field(seen.body, 'contents');
  const parts = Array.isArray(contents) ? field(contents[0], 'parts') : undefined;
  if (!Array.isArray(parts)) return undefined;
  const inline = field(parts[0], 'inlineData');
  const mimeType = field(inline, 'mimeType');
  const data = field(inline, 'data');
  const instruction = field(parts[1], 'text');
  return typeof mimeType === 'string' && typeof data === 'string' && typeof instruction === 'string' ? { mimeType, data, instruction } : undefined;
}

function field(value: unknown, name: string): unknown {
  return typeof value === 'object' && value !== null ? Reflect.get(value, name) : undefined;
}

export async function fakeGeminiApi(script: Scripted[]): Promise<Fake> {
  const seen: Seen[] = [];
  let served = 0;
  const server = http.createServer((request, response) => {
    const chunks: Buffer[] = [];
    request.on('data', (chunk: Buffer) => chunks.push(chunk));
    request.on('end', () => {
      let body: unknown = null;
      try {
        body = JSON.parse(Buffer.concat(chunks).toString('utf8'));
      } catch {
        body = null;
      }
      seen.push({ path: request.url ?? '', body, headers: request.headers });
      const answer = script[Math.min(served, script.length - 1)];
      served += 1;
      const send = () => {
        response.writeHead(answer.status, { 'content-type': answer.contentType ?? 'application/json', ...answer.headers });
        response.end(answer.body);
      };
      // The answer waits for the test to release it, so no limit is a race against a clock.
      if (answer.hold !== undefined) void answer.hold.then(send);
      else send();
    });
  });
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve));
  const address = server.address();
  if (address === null || typeof address === 'string') throw new Error('the fake is not listening on a port');
  return {
    url: `http://127.0.0.1:${address.port}`,
    seen,
    close: () =>
      new Promise((resolve) => {
        server.closeAllConnections();
        server.close(() => resolve());
      }),
  };
}

/** A transport to `url` on Node's `fetch`, with behaviour.json's backoff and waits recorded, not waited. */
export function transportTo(url: string, overrides: Partial<Transport> & { sleeps?: number[] } = {}): Transport {
  const { sleeps = [], ...rest } = overrides;
  return {
    fetch: (to, init) => fetch(to, init),
    baseUrl: url,
    apiKey: 'test-key',
    backoff: BEHAVIOUR_BACKOFF,
    sleep: async (ms) => void sleeps.push(ms),
    requestTimeoutMs: 10_000,
    now: () => Date.now(),
    ...rest,
  };
}
