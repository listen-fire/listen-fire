// The fake Messages API that `listen-fire modules test` starts for this module: it streams one text
// answer to every request, spending 10 input tokens and the request's `max_tokens` or 4 output
// tokens, whichever is fewer, and prints `listening <url>`. The module asks for a schema in the
// system prompt, so a request whose system prompt mentions a JSON schema is answered with JSON. The
// kit's proxy sits between it and the module and does the troubling (a slow down, a server error, a
// lost answer), so this fake only has to answer as the vendor does.

import http from 'node:http';

const INPUT_TOKENS = 10;
const OUTPUT_TOKENS = 4;

function field(value: unknown, key: string): unknown {
  return typeof value === 'object' && value !== null ? Reflect.get(value, key) : undefined;
}

/** The text of the request's system prompt, which the API takes as a string or as blocks. */
function systemOf(body: unknown): string {
  const system = field(body, 'system');
  if (typeof system === 'string') return system;
  if (!Array.isArray(system)) return '';
  return system.map((block) => field(block, 'text')).filter((text): text is string => typeof text === 'string').join('\n');
}

function streamOf(text: string, outputTokens: number): string {
  const events: Array<[string, unknown]> = [
    ['message_start', { type: 'message_start', message: { id: 'm', type: 'message', role: 'assistant', model: 'fake', content: [], stop_reason: null, stop_sequence: null, usage: { input_tokens: INPUT_TOKENS, output_tokens: 0 } } }],
    ['content_block_start', { type: 'content_block_start', index: 0, content_block: { type: 'text', text: '' } }],
    ['content_block_delta', { type: 'content_block_delta', index: 0, delta: { type: 'text_delta', text } }],
    ['content_block_stop', { type: 'content_block_stop', index: 0 }],
    ['message_delta', { type: 'message_delta', delta: { stop_reason: 'end_turn', stop_sequence: null }, usage: { output_tokens: outputTokens } }],
    ['message_stop', { type: 'message_stop' }],
  ];
  return events.map(([name, data]) => `event: ${name}\ndata: ${JSON.stringify(data)}\n\n`).join('');
}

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
    const ceiling = field(body, 'max_tokens');
    const outputTokens = Math.min(OUTPUT_TOKENS, typeof ceiling === 'number' ? ceiling : OUTPUT_TOKENS);
    const text = /JSON schema/i.test(systemOf(body)) ? '{"greeting":"hello"}' : 'Hello from the fake vendor';
    response.writeHead(200, { 'content-type': 'text/event-stream' });
    response.end(streamOf(text, outputTokens));
  });
});

server.listen(0, '127.0.0.1', () => {
  const address = server.address();
  if (address === null || typeof address === 'string') throw new Error('the fake is not listening on a port');
  console.log(`listening http://127.0.0.1:${address.port}`);
});
