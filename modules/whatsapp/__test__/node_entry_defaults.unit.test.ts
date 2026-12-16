// A caller outside this repository (the hosted platform) builds the names the
// package's Node entry exports from a token, a base URL and a fetch: the send
// client, and the adapter from its sources. Each still works there; the
// adapter's `download` answers the body Meta sent, as a stream, with its size.

import { ownedFileSource } from 'movement-engine/public/adapter';

import { WhatsappAdapter, WhatsappCloudClient, downloadIssuedMedia, downloadMetaMedia, whatsappNumbers } from '../index';

const silent = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };
const GRAPH = 'http://graph.test/v19.0';

/** A stand in for Meta: a media lookup answers a link and a size, a link answers bytes, an upload answers a media id and a send a message id. */
function meta(): { fetchImpl: typeof fetch; urls: string[] } {
  const urls: string[] = [];
  const fetchImpl: typeof fetch = async (input) => {
    const url = String(input);
    urls.push(url);
    if (url.endsWith('/media')) return new Response(JSON.stringify({ id: 'MEDIA-UP' }));
    if (url === `${GRAPH}/MEDIA-1`) return new Response(JSON.stringify({ url: 'http://graph.test/lookaside/MEDIA-1', file_size: 5 }));
    if (url.startsWith('http://graph.test/lookaside/')) return new Response('bytes', { headers: { 'content-type': 'image/png' } });
    return new Response(JSON.stringify({ messages: [{ id: 'wamid.OUT' }] }));
  };
  return { fetchImpl, urls };
}

const image = { source: () => new Uint8Array([1, 2, 3]), length: 3, filename: 'a.png', mimeType: 'image/png' };

async function textOf(source: AsyncIterable<Uint8Array>): Promise<string> {
  const chunks: Buffer[] = [];
  for await (const chunk of source) chunks.push(Buffer.from(chunk));
  return Buffer.concat(chunks).toString();
}

describe('what the Node entry exports, built from a token, a base URL and a fetch', () => {
  it('whatsappNumbers uploads a file, then sends it by id', async () => {
    const { fetchImpl, urls } = meta();
    const sender = whatsappNumbers({ accessToken: 'TOKEN', phoneNumberId: 'PN-1', graphBaseUrl: GRAPH, fetch: fetchImpl, log: silent })();
    expect(await sender.sendMediaMessage('+447700900001', image)).toBe('wamid.OUT');
    expect(urls).toEqual([`${GRAPH}/PN-1/media`, `${GRAPH}/PN-1/messages`]);
  });

  it('WhatsappCloudClient uploads a file', async () => {
    const { fetchImpl } = meta();
    const client = new WhatsappCloudClient({ accessToken: 'TOKEN', phoneNumberId: 'PN-1' }, { graphBaseUrl: GRAPH, fetch: fetchImpl, log: silent });
    expect(await client.uploadMedia(image)).toBe('MEDIA-UP');
  });

  it('downloadMetaMedia needs no log, and answers the body with the size Meta described', async () => {
    const { fetchImpl } = meta();
    const answer = await downloadMetaMedia({ graphBaseUrl: GRAPH, accessToken: 'TOKEN', fetch: fetchImpl }, 'MEDIA-1');
    expect(await textOf(answer.source)).toBe('bytes');
    expect(answer.size).toBe(5);
    expect(answer.contentType).toBe('image/png');
  });

  it('WhatsappAdapter downloads a media URL its sources issued', async () => {
    const { fetchImpl } = meta();
    const adapter = new WhatsappAdapter({
      sender: async () => whatsappNumbers({ accessToken: 'TOKEN', phoneNumberId: 'PN-1', graphBaseUrl: GRAPH, fetch: fetchImpl, log: silent })(),
      issued: async () => true,
      issuedMedia: (url) => downloadIssuedMedia({ fetch: fetchImpl }, url),
      files: { read: async function* () {} },
      log: silent,
    });
    const ref = { __brand: 'FileRef' as const, name: 'x', source: ownedFileSource({ adapterType: 'whatsapp', handle: 'http://graph.test/lookaside/MEDIA-1' }) };
    const answer = await adapter.download({ ref });
    expect(await textOf(answer.source)).toBe('bytes');
    expect(answer.contentType).toBe('image/png');
  });
});
