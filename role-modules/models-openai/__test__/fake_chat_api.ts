// A fake Chat Completions API on this machine, scripted like the Anthropic
// module's fake (fake_messages_api.ts): it answers a script in order, then
// repeats its last answer, and keeps every request it saw. Its streams are the
// chunks the repository's own fake OpenAI (modules/models/__test__/fake_vendors.ts)
// writes, so a reply here is one that fake could have sent.

import http from 'node:http';

import { BEHAVIOUR_BACKOFF, type Backoff, type Transport } from '../openai';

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
  refusal?: string;
  /** Function calls, each written in two argument pieces as the vendor streams them. */
  calls?: Array<{ name: string; arguments: string }>;
  finish: string | null;
  /** `undefined`: the stream carries a usage chunk of 10 and 4; `null`: none. */
  usage?: { prompt: number; completion: number; cached?: number } | null;
}

/** One streamed completion as `data:` lines, ended with `[DONE]`. */
export function streamOf(chunks: Chunks): string {
  const base = { id: 'chatcmpl-fake', object: 'chat.completion.chunk', created: 0, model: 'fake' };
  const data: unknown[] = [];
  if (chunks.text !== undefined) data.push({ ...base, choices: [{ index: 0, delta: { role: 'assistant', content: chunks.text }, finish_reason: null }] });
  if (chunks.refusal !== undefined) data.push({ ...base, choices: [{ index: 0, delta: { role: 'assistant', refusal: chunks.refusal }, finish_reason: null }] });
  (chunks.calls ?? []).forEach((call, index) => {
    const half = Math.ceil(call.arguments.length / 2);
    data.push({ ...base, choices: [{ index: 0, delta: { tool_calls: [{ index, id: `call_${index}`, type: 'function', function: { name: call.name, arguments: call.arguments.slice(0, half) } }] }, finish_reason: null }] });
    data.push({ ...base, choices: [{ index: 0, delta: { tool_calls: [{ index, function: { arguments: call.arguments.slice(half) } }] }, finish_reason: null }] });
  });
  data.push({ ...base, choices: [{ index: 0, delta: {}, finish_reason: chunks.finish }] });
  const usage = chunks.usage === undefined ? { prompt: 10, completion: 4 } : chunks.usage;
  if (usage !== null) {
    data.push({
      ...base,
      choices: [],
      usage: { prompt_tokens: usage.prompt, completion_tokens: usage.completion, total_tokens: usage.prompt + usage.completion, ...(usage.cached !== undefined ? { prompt_tokens_details: { cached_tokens: usage.cached } } : {}) },
    });
  }
  return [...data.map((one) => JSON.stringify(one)), '[DONE]'].map((line) => `data: ${line}\n\n`).join('');
}

export async function fakeChatApi(script: Scripted[]): Promise<Fake> {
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
