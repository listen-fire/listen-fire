// A caller outside this repository (the hosted platform) builds the names the
// package's Node entry exports from a token, a base URL and a fetch: the
// client, the module over what a host adds to it, and the adapter from its
// sources. Each still works there; the adapter's `download` answers the body
// Slack sent, as a stream, with the size `files.info` states. A module served
// by Node moves no file bytes, and the kit says so by name.

import { filesOnNode } from 'module-kit/serve';
import { ownedFileSource } from 'movement-engine/public/adapter';

import { SlackAdapter, createSlackClient, defineSlackModule, slackModule, slackModuleWith } from '../index';

const silent = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

/** A stand in for Slack: `files.info` names a download link, the link answers bytes. */
const slack: typeof fetch = async (input) => {
  const url = String(input);
  if (url.endsWith('/files.info')) return Response.json({ ok: true, file: { id: 'F1', size: 5, mimetype: 'audio/ogg', url_private_download: 'http://slack.test/files-pri/T1-F1/voice.ogg' } });
  if (url === 'http://slack.test/files-pri/T1-F1/voice.ogg') return new Response('bytes', { headers: { 'content-type': 'audio/ogg' } });
  return Response.json({ ok: true });
};

const ref = { __brand: 'FileRef' as const, name: 'voice.ogg', source: ownedFileSource({ adapterType: 'slack', handle: 'F1' }) };

async function textOf(source: AsyncIterable<Uint8Array>): Promise<string> {
  const decoder = new TextDecoder();
  let text = '';
  for await (const chunk of source) text += decoder.decode(chunk, { stream: true });
  return text;
}

describe('what the Node entry exports, built from a token, a base URL and a fetch', () => {
  it('SlackAdapter, built from its sources, answers a download as the body Slack sent with the size files.info states', async () => {
    const client = createSlackClient({ token: 'xoxb-node-entry', baseUrl: 'http://slack.test/api/', fetch: slack });
    const adapter = new SlackAdapter({
      client: async () => client,
      missingClient: () => 'no client',
      tenant: 't',
      log: silent,
      fetch: slack,
      files: { read: async function* () {} },
      compose: async () => '',
    });
    const answer = await adapter.download({ ref });
    expect(await textOf(answer.source)).toBe('bytes');
    expect(answer.size).toBe(5);
    expect(answer.contentType).toBe('audio/ogg');
  });

  it('slackModuleWith takes what a host adds and nothing for file bytes', () => {
    expect(slackModuleWith({ chat: async () => 'composed' }).name).toBe('@lf/slack');
    expect(defineSlackModule().name).toBe('@lf/slack');
  });
});

describe('the module served by Node', () => {
  it('is refused a file by the kit, by name', async () => {
    const files = filesOnNode(slackModule);
    await expect(files.read(ref)).rejects.toThrow('files are served to a module built as a component in this release');
    await expect(files.put({ bytes: new Uint8Array() })).rejects.toThrow('files are served to a module built as a component in this release');
  });
});
