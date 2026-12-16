// A caller outside this repository (the hosted platform) builds the names the
// package's Node entry exports the way it did before file bytes moved out of
// the client: with no upload body and no handover, and with no log for a media
// download. Each still uploads and downloads there.

import { fileValue, ownedFileSource } from 'movement-engine/public/adapter';

import { WhatsappAdapter, WhatsappCloudClient, downloadMetaMedia, whatsappNumbers } from '../index';

const silent = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };
const GRAPH = 'http://graph.test/v19.0';

interface Seen {
  url: string;
  body: unknown;
}

/** A stand in for Meta: records each request, answers an upload with a media id, a media lookup with a link, a link with bytes and a send with a message id. */
function meta(): { fetchImpl: typeof fetch; seen: Seen[] } {
  const seen: Seen[] = [];
  const fetchImpl: typeof fetch = async (input, init) => {
    const url = String(input);
    seen.push({ url, body: init?.body });
    if (url.endsWith('/media')) return new Response(JSON.stringify({ id: 'MEDIA-UP' }));
    if (url === `${GRAPH}/MEDIA-1`) return new Response(JSON.stringify({ url: 'https://lookaside.test/MEDIA-1' }));
    if (url.startsWith('https://lookaside.test/')) return new Response('bytes', { headers: { 'content-type': 'image/png' } });
    return new Response(JSON.stringify({ messages: [{ id: 'wamid.OUT' }] }));
  };
  return { fetchImpl, seen };
}

const image = { buffer: new Uint8Array([1, 2, 3]), filename: 'a.png', mimeType: 'image/png' };

function isForm(body: unknown): boolean {
  return body instanceof FormData;
}

describe('what the Node entry exports, built the way it was before', () => {
  it('whatsappNumbers, given no upload body, uploads a file as a form and sends it by id', async () => {
    const { fetchImpl, seen } = meta();
    const sender = whatsappNumbers({ accessToken: 'TOKEN', phoneNumberId: 'PN-1', graphBaseUrl: GRAPH, fetch: fetchImpl, log: silent })();
    expect(await sender.sendMediaMessage('+447700900001', image)).toBe('wamid.OUT');
    expect(seen.map((s) => s.url)).toEqual([`${GRAPH}/PN-1/media`, `${GRAPH}/PN-1/messages`]);
    expect(isForm(seen[0]?.body)).toBe(true);
  });

  it('WhatsappCloudClient, given no upload body, uploads a file as a form', async () => {
    const { fetchImpl, seen } = meta();
    const client = new WhatsappCloudClient({ accessToken: 'TOKEN', phoneNumberId: 'PN-1' }, { graphBaseUrl: GRAPH, fetch: fetchImpl, log: silent });
    expect(await client.uploadMedia(image.buffer, image.filename, image.mimeType)).toBe('MEDIA-UP');
    expect(isForm(seen[0]?.body)).toBe(true);
  });

  it('downloadMetaMedia needs no log', async () => {
    const { fetchImpl } = meta();
    const response = await downloadMetaMedia({ graphBaseUrl: GRAPH, accessToken: 'TOKEN', fetch: fetchImpl }, 'MEDIA-1');
    expect(await response.text()).toBe('bytes');
  });

  describe('WhatsappAdapter, given no handover', () => {
    function adapterOver(fetchImpl: typeof fetch): WhatsappAdapter {
      const sender = whatsappNumbers({ accessToken: 'TOKEN', phoneNumberId: 'PN-1', graphBaseUrl: GRAPH, fetch: fetchImpl, log: silent });
      return new WhatsappAdapter({
        sender: async (phoneNumberId) => sender(phoneNumberId),
        issued: async () => true,
        fetch: fetchImpl,
        readFile: async () => image.buffer,
        log: silent,
      });
    }

    it('hands a download to the engine', async () => {
      const { fetchImpl } = meta();
      const ref = { __brand: 'FileRef' as const, name: 'x', source: ownedFileSource({ adapterType: 'whatsapp', handle: 'https://lookaside.test/MEDIA-1' }) };
      const answer = await adapterOver(fetchImpl).resolveFileRef({ ref });
      expect('stream' in answer && answer.contentType).toBe('image/png');
    });

    it('sends a file it is handed', async () => {
      const { fetchImpl, seen } = meta();
      const file = fileValue({ __brand: 'FileRef', name: 'a.png', contentType: 'image/png', source: ownedFileSource({ adapterType: 'gmail', handle: 'h' }) });
      const written = await adapterOver(fetchImpl).createRecord({
        mutationContext: { source: { type: 'api' }, occurredAt: '2026-10-19T00:00:00.000Z' },
        recordType: 'Message',
        fields: { Body: 'look', File: file },
        parentLinks: [{ recordType: 'Message', externalId: 'wamid.IN', edgeName: 'Replies', data: { from: '447700900001' } }],
      });
      expect(written.externalId).toBe('wamid.OUT');
      expect(seen.map((s) => s.url)).toEqual([`${GRAPH}/PN-1/media`, `${GRAPH}/PN-1/messages`]);
    });
  });
});
