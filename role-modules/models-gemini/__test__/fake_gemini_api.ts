// A fake Gemini API on this machine, scripted like the other role modules'
// fakes: it answers a script in order, then repeats its last answer, and keeps
// every request it saw. Its streams are the chunks the repository's own fake
// Gemini (modules/models/__test__/fake_vendors.ts) writes, so a reply here is
// one that fake could have sent.

import http from 'node:http';

import { BEHAVIOUR_BACKOFF, type Backoff, type Transport } from '../gemini';

export type Scripted =
  | { stream: string; headers?: Record<string, string>; hold?: Promise<void> }
  | { status: number; body: string; contentType?: string; headers?: Record<string, string> };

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

export interface Chunks {
  text?: string;
  /** A thought summary, as the vendor streams one (a part with `thought: true`). */
  thought?: string;
  signature?: string;
  /** Function calls, each whole in one part, as the vendor streams them. */
  calls?: Array<{ name: string; args?: unknown }>;
  /** Parts as the vendor might send them that the module does not carry. */
  otherParts?: unknown[];
  /** `undefined`: STOP; `null`: the stream carries no finish reason. */
  finish?: string | null;
  finishMessage?: string;
  /** `undefined`: the stream carries usage of 10 in and 4 out; `null`: none. */
  usage?: { prompt: number; candidates: number; thoughts?: number; cached?: number } | null;
  blockReason?: string;
}

/** One streamed reply as `data:` events, as the vendor writes them. */
export function streamOf(chunks: Chunks): string {
  const data: unknown[] = [];
  if (chunks.blockReason !== undefined) data.push({ promptFeedback: { blockReason: chunks.blockReason } });
  const parts: unknown[] = [
    ...(chunks.thought !== undefined || chunks.signature !== undefined ? [{ thought: true, text: chunks.thought ?? '', ...(chunks.signature !== undefined ? { thoughtSignature: chunks.signature } : {}) }] : []),
    ...(chunks.text !== undefined ? [{ text: chunks.text }] : []),
    ...(chunks.calls ?? []).map((call) => ({ functionCall: { name: call.name, ...(call.args !== undefined ? { args: call.args } : {}) } })),
    ...(chunks.otherParts ?? []),
  ];
  data.push({ candidates: [{ content: { role: 'model', parts }, index: 0 }], responseId: 'fake-response', modelVersion: 'fake' });
  const finish = chunks.finish === undefined ? 'STOP' : chunks.finish;
  const usage = chunks.usage === undefined ? { prompt: 10, candidates: 4 } : chunks.usage;
  data.push({
    candidates: [{ content: { role: 'model', parts: [] }, ...(finish !== null ? { finishReason: finish } : {}), ...(chunks.finishMessage !== undefined ? { finishMessage: chunks.finishMessage } : {}), index: 0 }],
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
  });
  return data.map((one) => `data: ${JSON.stringify(one)}\r\n\r\n`).join('');
}

export async function fakeGeminiApi(script: Scripted[]): Promise<Fake> {
  const seen: Seen[] = [];
  let served = 0;
  const server = http.createServer((request, response) => {
    const chunks: Buffer[] = [];
    request.on('data', (chunk: Buffer) => chunks.push(chunk));
    request.on('end', () => {
      const raw = Buffer.concat(chunks).toString('utf8');
      let body: unknown = null;
      try {
        body = JSON.parse(raw);
      } catch {
        body = null;
      }
      seen.push({ path: request.url ?? '', body, headers: request.headers });
      const answer = script[Math.min(served, script.length - 1)];
      served += 1;
      const send = () => {
        if ('stream' in answer) {
          response.writeHead(200, { 'content-type': 'text/event-stream', ...answer.headers });
          response.end(answer.stream);
        } else {
          response.writeHead(answer.status, { 'content-type': answer.contentType ?? 'application/json', ...answer.headers });
          response.end(answer.body);
        }
      };
      // The answer waits for the test to release it, so no limit is a race against a clock.
      if ('hold' in answer && answer.hold !== undefined) void answer.hold.then(send);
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
  const backoff: Backoff = BEHAVIOUR_BACKOFF;
  return {
    fetch: (to, init) => fetch(to, init),
    baseUrl: url,
    apiKey: 'test-key',
    backoff,
    sleep: async (ms) => void sleeps.push(ms),
    requestTimeoutMs: 10_000,
    now: () => Date.now(),
    ...rest,
  };
}
