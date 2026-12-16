// A caller outside this repository (the hosted platform) builds the names the
// package's Node entry exports the way it did before file bytes moved out of
// the adapter: the adapter from its sources with no handover, the client from
// a token and a fetch, and the module with a file reader that answers a Buffer.
// Each still downloads there. The component's own form, which has no Node
// stream to hand over, says so.

import { ownedFileSource } from 'movement-engine/public/adapter';

import { SlackAdapter, createSlackClient, slackModuleWith } from '../index';
import { SlackAdapter as ComponentAdapter } from '../adapter';
import { defineSlackModule } from '../slack_module';

const silent = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

/** A stand in for Slack: `files.info` names a download link, the link answers bytes. */
const slack: typeof fetch = async (input) => {
  const url = String(input);
  if (url.endsWith('/files.info')) return Response.json({ ok: true, file: { id: 'F1', url_private_download: 'https://files.test/F1/download' } });
  if (url === 'https://files.test/F1/download') return new Response('bytes', { headers: { 'content-type': 'audio/ogg' } });
  return Response.json({ ok: true });
};

const ref = { __brand: 'FileRef' as const, name: 'voice.ogg', source: ownedFileSource({ adapterType: 'slack', handle: 'F1' }) };

function sourcesOver(fetchImpl: typeof fetch) {
  const client = createSlackClient({ token: 'xoxb-node-entry', baseUrl: 'http://slack.test/api/', fetch: fetchImpl });
  return {
    client: async () => client,
    missingClient: () => 'no client',
    tenant: 't',
    log: silent,
    fetch: fetchImpl,
    readFile: async () => ({ body: new Uint8Array() }),
    compose: async () => '',
  };
}

describe('what the Node entry exports, built the way it was before', () => {
  it('SlackAdapter, given no handover, hands a download to the engine as a Node stream', async () => {
    const answer = await new SlackAdapter(sourcesOver(slack)).resolveFileRef({ ref });
    if (!('stream' in answer)) throw new Error('expected a stream');
    const chunks: Buffer[] = [];
    for await (const chunk of answer.stream) chunks.push(Buffer.from(chunk));
    expect(Buffer.concat(chunks).toString()).toBe('bytes');
    expect(answer.contentType).toBe('audio/ogg');
  });

  it('slackModuleWith still takes a file reader that answers a Buffer', () => {
    const readFile = async () => ({ body: Buffer.from('x') });
    expect(slackModuleWith({ readFile }).name).toBe('@lf/slack');
  });
});

describe('the component form', () => {
  it('says it cannot move file bytes yet, before it asks Slack anything', async () => {
    let asked = 0;
    const counting: typeof fetch = async (...args) => {
      asked += 1;
      return slack(...args);
    };
    await expect(new ComponentAdapter(sourcesOver(counting)).resolveFileRef({ ref })).rejects.toThrow(
      'this module cannot move file bytes when it runs as a component yet, because only a Node process can hand a download through.',
    );
    expect(asked).toBe(0);
  });

  it('is the same module as the Node entry gives, with no Node handover', () => {
    expect(defineSlackModule().name).toBe('@lf/slack');
  });
});
