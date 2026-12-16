// What a write's failure says of the write the program asked for. Posting
// first makes sure the bot is in the channel (`conversations.join`, itself a
// write); whether that step fails says nothing of the message, which was never
// sent. A refusal with Slack's own words for the blocks keeps both its words
// and the verdict.

import { writeFailureUnder } from 'engine-contracts';

import { createSlackClient } from '../api_client';
import { createUnifiedMessage } from '../write';

const silent = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };
let tokens = 0;

/** Slack answering each method as `answers` says (a function of the call number), and every method asked, in order. */
function slack(answers: Record<string, (call: number) => Response>): { fetch: typeof fetch; asked: string[] } {
  const asked: string[] = [];
  const hostFetch: typeof fetch = async (input) => {
    const method = String(input).split('/').pop() ?? '';
    asked.push(method);
    const answer = answers[method];
    return answer === undefined ? Response.json({ ok: true }) : answer(asked.filter((other) => other === method).length);
  };
  return { fetch: hostFetch, asked };
}

function post(stub: ReturnType<typeof slack>, fields: Record<string, unknown>) {
  const client = createSlackClient({ token: `xoxb-outcome-${(tokens += 1)}`, fetch: stub.fetch, retry: { sleep: async () => {} } });
  const host = { log: silent, fetch: stub.fetch, readFile: async () => ({ body: new Uint8Array() }) };
  return createUnifiedMessage({ client, host, anchor: { kind: 'post', channelId: 'C1' }, fields }).then(
    () => undefined,
    (error: unknown) => error,
  );
}

describe('a post that fails', () => {
  it('keeps Slack\'s own words for blocks it refuses, and says the write was not applied', async () => {
    const stub = slack({
      'conversations.info': () => Response.json({ ok: true, channel: { is_member: true } }),
      'chat.postMessage': () => Response.json({ ok: false, error: 'invalid_blocks', response_metadata: { messages: ['[ERROR] bad block'] } }),
    });
    const error = await post(stub, { text: 'hi', blocks: [{ type: 'section' }] });
    expect(error).toMatchObject({ message: expect.stringContaining('Slack rejected the post (invalid_blocks) — [ERROR] bad block') });
    expect(writeFailureUnder(error)).toEqual({ code: 'write_not_applied' });
  });

  it('says it was not applied when the bot could not join the channel: the message was never sent', async () => {
    const stub = slack({
      'conversations.info': () => Response.json({ ok: true, channel: { is_member: false } }),
      'conversations.join': () => new Response('down', { status: 500 }),
    });
    const error = await post(stub, { text: 'hi' });
    expect(stub.asked).toEqual(['conversations.info', 'conversations.join']);
    expect(error).toMatchObject({ message: expect.stringContaining('nothing was posted') });
    expect(writeFailureUnder(error)).toEqual({ code: 'write_not_applied' });
  });

  it('says it may have been applied when the message itself got a server error, and sends it once', async () => {
    const stub = slack({
      'conversations.info': () => Response.json({ ok: true, channel: { is_member: true } }),
      'chat.postMessage': () => new Response('down', { status: 502 }),
    });
    const error = await post(stub, { text: 'hi' });
    expect(stub.asked.filter((method) => method === 'chat.postMessage')).toHaveLength(1);
    expect(writeFailureUnder(error)).toEqual({ code: 'write_may_have_applied' });
  });
});
