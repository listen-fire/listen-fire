// A fake Messages API on this machine, the TypeScript twin of the fake the
// built in client is tested against (crates/lf/src/anthropic.rs `fake_anthropic`,
// `stream_of`): it answers a script in order, then repeats its last answer, and
// keeps every request it saw.

import http from 'node:http';

import { BEHAVIOUR_BACKOFF, type Backoff, type Transport } from '../anthropic';

export type Scripted =
  | { stream: string; headers?: Record<string, string>; delayMs?: number }
  | { status: number; body: string; contentType?: string; headers?: Record<string, string> };

export interface Seen {
  body: unknown;
  headers: http.IncomingHttpHeaders;
}

export interface Fake {
  url: string;
  seen: Seen[];
  close(): Promise<void>;
}

/** A message as the provider streams it: `[type, text]` blocks, the stop reason and usage. */
export function streamOf(blocks: Array<[string, string]>, stopReason: string, usage: { input: number; output: number; cacheRead?: number; cacheCreation?: number }): string {
  const startUsage = {
    input_tokens: usage.input,
    output_tokens: 0,
    ...(usage.cacheRead !== undefined ? { cache_read_input_tokens: usage.cacheRead } : {}),
    ...(usage.cacheCreation !== undefined ? { cache_creation_input_tokens: usage.cacheCreation } : {}),
  };
  const events: Array<[string, unknown]> = [
    ['message_start', { type: 'message_start', message: { id: 'm', type: 'message', role: 'assistant', model: 'fake', content: [], stop_reason: null, stop_sequence: null, usage: startUsage } }],
  ];
  blocks.forEach(([kind, text], index) => {
    const bodyKey = kind === 'thinking' ? 'thinking' : 'text';
    events.push(['content_block_start', { type: 'content_block_start', index, content_block: { type: kind, [bodyKey]: '' } }]);
    if (text !== '') {
      const delta = kind === 'thinking' ? { type: 'thinking_delta', thinking: text } : { type: 'text_delta', text };
      events.push(['content_block_delta', { type: 'content_block_delta', index, delta }]);
    }
    events.push(['content_block_stop', { type: 'content_block_stop', index }]);
  });
  events.push(['message_delta', { type: 'message_delta', delta: { stop_reason: stopReason, stop_sequence: null }, usage: { output_tokens: usage.output } }]);
  events.push(['message_stop', { type: 'message_stop' }]);
  return events.map(([name, data]) => `event: ${name}\ndata: ${JSON.stringify(data)}\n\n`).join('');
}

export async function fakeAnthropic(script: Scripted[]): Promise<Fake> {
  const seen: Seen[] = [];
  let served = 0;
  const server = http.createServer((request, response) => {
    const chunks: Buffer[] = [];
    request.on('data', (chunk: Buffer) => chunks.push(chunk));
    request.on('end', () => {
      const text = Buffer.concat(chunks).toString('utf8');
      let body: unknown = null;
      try {
        body = JSON.parse(text);
      } catch {
        body = null;
      }
      seen.push({ body, headers: request.headers });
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
      const delay = 'stream' in answer ? (answer.delayMs ?? 0) : 0;
      if (delay > 0) setTimeout(send, delay);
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
