// A caller outside this repository (the hosted platform) builds the names the
// package's Node entry exports the way it did before file bytes moved out of
// the adapter: the client from a token, a base URL and a fetch, the adapter
// from its sources with no handover. Each still sends and downloads there. The
// component's own form, which has no Node stream to hand over, says so.

import { ownedFileSource } from 'movement-engine/public/adapter';

import { TelegramAdapter, TelegramClient } from '../index';
import { TelegramAdapter as ComponentAdapter } from '../adapter';

const silent = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };
const BASE = 'http://bot.test';

/** A stand in for Telegram: a file lookup answers a path, a path answers bytes, a send answers a message. */
function telegram(): { fetchImpl: typeof fetch; urls: string[] } {
  const urls: string[] = [];
  const fetchImpl: typeof fetch = async (input) => {
    const url = String(input);
    urls.push(url);
    if (url.endsWith('/getFile')) return new Response(JSON.stringify({ ok: true, result: { file_id: 'F', file_unique_id: 'U', file_path: 'documents/F.bin' } }));
    if (url.includes('/file/bot')) return new Response('bytes', { headers: { 'content-type': 'audio/ogg' } });
    return new Response(JSON.stringify({ ok: true, result: { message_id: 7 } }));
  };
  return { fetchImpl, urls };
}

const ref = { __brand: 'FileRef' as const, name: 'voice.ogg', source: ownedFileSource({ adapterType: 'telegram', handle: 'F' }) };

function sourcesOver(fetchImpl: typeof fetch) {
  const client = new TelegramClient('TOKEN', BASE, fetchImpl);
  return { client: async () => client, missingClient: () => 'no client', log: silent };
}

describe('what the Node entry exports, built the way it was before', () => {
  it('TelegramClient, built from a token, a base URL and a fetch, sends a message', async () => {
    const { fetchImpl, urls } = telegram();
    const sent = await new TelegramClient('TOKEN', BASE, fetchImpl).sendMessage({ chat_id: '42', text: 'hi' });
    expect(sent.message_id).toBe(7);
    expect(urls).toEqual([`${BASE}/botTOKEN/sendMessage`]);
  });

  it('TelegramAdapter, given no handover, hands a download to the engine as a Node stream', async () => {
    const { fetchImpl } = telegram();
    const answer = await new TelegramAdapter(sourcesOver(fetchImpl)).resolveFileRef({ ref });
    if (!('stream' in answer)) throw new Error('expected a stream');
    const chunks: Buffer[] = [];
    for await (const chunk of answer.stream) chunks.push(Buffer.from(chunk));
    expect(Buffer.concat(chunks).toString()).toBe('bytes');
    expect(answer.contentType).toBe('audio/ogg');
  });

  it('TelegramAdapter sends a message', async () => {
    const { fetchImpl, urls } = telegram();
    const written = await new TelegramAdapter(sourcesOver(fetchImpl)).createRecord({
      mutationContext: { source: { type: 'api' }, occurredAt: '2026-10-19T00:00:00.000Z' },
      recordType: 'Message',
      fields: { Text: 'hi', 'Chat Id': '42' },
    });
    expect(written.externalId).toBe('7');
    expect(urls).toEqual([`${BASE}/botTOKEN/sendMessage`]);
  });
});

describe('the adapter a component builds, with no Node stream to hand over', () => {
  it('says this module cannot move file bytes when it runs as a component yet, and does not ask Telegram', async () => {
    const { fetchImpl, urls } = telegram();
    const outcome = await new ComponentAdapter(sourcesOver(fetchImpl)).resolveFileRef({ ref }).catch((error: unknown) => error);
    expect(outcome).toBeInstanceOf(Error);
    expect(outcome instanceof Error && outcome.message).toContain('this module cannot move file bytes when it runs as a component yet');
    expect(urls).toEqual([]);
  });

  it('still sends a message', async () => {
    const { fetchImpl } = telegram();
    const written = await new ComponentAdapter(sourcesOver(fetchImpl)).createRecord({
      mutationContext: { source: { type: 'api' }, occurredAt: '2026-10-19T00:00:00.000Z' },
      recordType: 'Message',
      fields: { Text: 'hi', 'Chat Id': '42' },
    });
    expect(written.externalId).toBe('7');
  });
});
