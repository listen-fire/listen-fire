// An email lists as many attachments as its sender chooses, and each attachment's read lists them again, so the
// calls grow with the square of the count. The module keeps an email only up to a limit, and fails by name past it.

import type { ModuleCredential } from 'module-kit';
import type { FileRef, InboundCheckInput } from 'movement-engine/public/adapter';

import { refusingKv } from 'module-kit';
import { lentContext } from 'module-kit/in_process';

import { resendModule } from '../index';
import { svixSignature } from '../svix';

const silent = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };
const SECRET = `whsec_${Buffer.from('resend-secret').toString('base64')}`;
const RECEIVED = JSON.stringify({ type: 'email.received', data: { email_id: 'em_1', from: 'ada@example.com', to: ['in+k@lf.test'] } });

/** A listing of `count` attachments, `perPage` to a page, each page saying whether more follow. */
function load(options: { count: number; settings?: Record<string, string>; endless?: boolean; perPage?: number }) {
  const calls: string[] = [];
  const perPage = options.perPage ?? 100;
  const fetch: typeof globalThis.fetch = async (url) => {
    const text = String(url);
    calls.push(text);
    if (!text.includes('/attachments?')) return new Response(JSON.stringify({ id: 'em_1', from: 'ada@example.com', to: ['in+k@lf.test'], subject: 's' }));
    const after = new URL(text).searchParams.get('after');
    const start = after === null ? 0 : Number(after.slice(1)) + 1;
    const end = Math.min(start + perPage, options.count);
    const data = Array.from({ length: end - start }, (_, i) => ({ id: `a${start + i}`, filename: `f${start + i}.txt`, download_url: 'https://files.example/f' }));
    return new Response(JSON.stringify({ data, has_more: options.endless === true || end < options.count }));
  };
  const credential: ModuleCredential = { name: 'resend', fields: async () => ({ apiKey: 're_1' }), update: async () => {} };
  const adapter = resendModule.create(
    lentContext({
      tenant: 'team-1',
      credential,
      fetch,
      log: silent,
      files: { put: async () => ({ __brand: 'FileRef' as const }), read: async function* () {} },
      kv: refusingKv('no kv'),
      validateResults: false,
      constructionArgs: options.settings ?? {},
    }),
  );
  return { adapter, calls };
}

function post(): InboundCheckInput {
  const id = 'msg_1';
  const timestamp = String(Math.floor(Date.now() / 1000));
  const headers = { 'svix-id': id, 'svix-timestamp': timestamp, 'svix-signature': `v1,${svixSignature({ secret: SECRET, id, timestamp, body: RECEIVED })}` };
  return { request: { method: 'POST', path: '/mail', query: '', headers, body: Buffer.from(RECEIVED).toString('base64') }, secret: SECRET };
}

const listings = (calls: string[]) => calls.filter((call) => call.includes('/attachments?'));
const text = (answer: { outcome: string }) => ('text' in answer && typeof answer.text === 'string' ? answer.text : '');

describe('@lf/resend bounds the attachments of one email', () => {
  it('lists an email of 50 attachments once at the door, and keeps it', async () => {
    const { adapter, calls } = load({ count: 50 });
    const answer = await adapter.checkInbound!(post());
    expect(answer.outcome).toBe('accepted');
    expect(listings(calls)).toHaveLength(1);
  });

  it('refuses an email of 51 by name, with a 406 that names the setting, and starts no run', async () => {
    const { adapter } = load({ count: 51 });
    const answer = await adapter.checkInbound!(post());
    expect(answer).toMatchObject({ outcome: 'reply', status: 406 });
    expect(text(answer)).toBe(
      'resend: email em_1 lists more than 50 attachments, the most this module keeps for one email (the setting max_attachments_per_email), so it started no run.',
    );
  });

  it('takes the limit from the setting: 60 keeps 51, and 2 refuses 3', async () => {
    expect((await load({ count: 51, settings: { max_attachments_per_email: '60' } }).adapter.checkInbound!(post())).outcome).toBe('accepted');
    expect((await load({ count: 3, settings: { max_attachments_per_email: '2' } }).adapter.checkInbound!(post())).outcome).toBe('reply');
  });

  it.each([['0'], ['-1'], ['many'], ['1.5'], ['']])('fails by name on the setting %j, and does not use the default', async (value) => {
    await expect(load({ count: 1, settings: { max_attachments_per_email: value } }).adapter.checkInbound!(post())).rejects.toThrow(/max_attachments_per_email/);
  });

  it('refuses a read of an email that lists more than the limit, rather than listing it all', async () => {
    const { adapter, calls } = load({ count: 51 });
    const ref = { __brand: 'FileRef', name: 'f', source: { kind: 'owned', adapterType: 'resend', handle: 'resend:em_1/a0' } } as FileRef;
    await expect(adapter.resolveFileRef?.({ ref })).rejects.toThrow(/lists more than 50 attachments/);
    expect(listings(calls)).toHaveLength(1);
  });

  it('fails by name, and never keeps a short list, when the listing is still going after its page ceiling', async () => {
    const { adapter, calls } = load({ count: 100000, endless: true, perPage: 1, settings: { max_attachments_per_email: '100000' } });
    await expect(adapter.checkInbound!(post())).rejects.toThrow('resend: the attachment listing of email em_1 was still going after 100 pages, so it was cut off rather than kept short.');
    expect(listings(calls)).toHaveLength(100);
  });
});
