// What a write along a message's edges says about whether it was applied: a
// refusal by Meta is "not applied", a failure that may have reached Meta is
// "may have applied" and is not sent again.

import type { CredentialFields, ModuleCredential } from 'module-kit/define';

import { refusingKv } from 'module-kit/in_process';

import type { WriteInput } from 'movement-engine/public/adapter';

import { loadedWhatsapp, refusingStreams } from './loaded';
import { whatsappModule } from '../index';

const silent = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };
const OWN: CredentialFields = { accessToken: 'TOKEN', phoneNumberId: 'PN-1' };
const credential: ModuleCredential = { name: 'whatsapp', fields: async () => OWN, update: async () => {} };

function loadAnswering(answer: () => Response) {
  const urls: string[] = [];
  const fetch: typeof globalThis.fetch = async (url) => {
    urls.push(String(url));
    return answer();
  };
  const loaded = loadedWhatsapp(whatsappModule, { tenant: 'team-1', credential, fetch, log: silent, files: refusingStreams('no files'), kv: refusingKv('no kv') });
  return { adapter: loaded.adapter, urls };
}

const mutationContext = { source: { type: 'api' as const }, occurredAt: '2026-10-19T00:00:00.000Z' };
const along = (edgeName: string, fields: Record<string, unknown>, recordType: string): WriteInput => ({
  mutationContext,
  recordType,
  fields,
  parentLinks: [{ recordType: 'Message', externalId: 'wamid.IN', edgeName, data: { from: '447700900001' } }],
});

const writes = {
  reply: along('Replies', { Body: 'hi' }, 'Message'),
  reaction: along('Reactions', { Emoji: '👍' }, 'Reaction'),
  typing: along('Typing', {}, 'Typing'),
};

describe('a write Meta refuses is not applied', () => {
  for (const [name, write] of Object.entries(writes)) {
    it(`${name}: a 400 says so and is sent once`, async () => {
      const { adapter, urls } = loadAnswering(() => new Response('{"error":{"message":"outside the window"}}', { status: 400 }));
      await expect(adapter.createRecord(write)).rejects.toMatchObject({ writeOutcome: 'not_applied' });
      expect(urls).toHaveLength(1);
    });
  }
});

describe('a write that may have reached Meta is reported as may have applied, and sent once', () => {
  for (const [name, write] of Object.entries(writes)) {
    for (const code of [408, 500]) {
      it(`${name}: a ${code}`, async () => {
        const { adapter, urls } = loadAnswering(() => new Response('', { status: code }));
        await expect(adapter.createRecord(write)).rejects.toMatchObject({ writeOutcome: 'may_have_applied' });
        expect(urls).toHaveLength(1);
      });
    }
  }
});

describe('a failed answer that is neither a 4xx nor one the kit sends again is reported as may have applied', () => {
  for (const [name, write] of Object.entries(writes)) {
    for (const code of [501, 302]) {
      it(`${name}: a ${code}`, async () => {
        const { adapter, urls } = loadAnswering(() => new Response('', { status: code }));
        await expect(adapter.createRecord(write)).rejects.toMatchObject({ writeOutcome: 'may_have_applied' });
        expect(urls).toHaveLength(1);
      });
    }
  }
});

describe('a body that cannot be read never changes the kind the status decided', () => {
  const brokenBody = (status: number) => (): Response => new Response(new ReadableStream({ start(controller) { controller.error(new Error('socket hang up')); } }), { status });
  for (const [name, write] of Object.entries(writes)) {
    it(`${name}: a 400 is not applied`, async () => {
      const { adapter } = loadAnswering(brokenBody(400));
      await expect(adapter.createRecord(write)).rejects.toMatchObject({ writeOutcome: 'not_applied' });
    });
    it(`${name}: a 501 may have applied`, async () => {
      const { adapter } = loadAnswering(brokenBody(501));
      await expect(adapter.createRecord(write)).rejects.toMatchObject({ writeOutcome: 'may_have_applied' });
    });
  }
});
