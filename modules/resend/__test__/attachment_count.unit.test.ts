// An email lists as many attachments as its sender chooses, and each attachment's read lists them again. The email
// always arrives with every attachment Resend lists; the files up to a limit are readable, and reading one past it
// fails by name with no request.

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

describe('@lf/resend bounds the attachments of one email', () => {
  it('lists an email of 50 attachments once at the door, and keeps it', async () => {
    const { adapter, calls } = load({ count: 50 });
    const answer = await adapter.checkInbound!(post());
    expect(answer.outcome).toBe('accepted');
    expect(listings(calls)).toHaveLength(1);
  });

  it('keeps an email of 51: 51 entries in order, file 50 reads, and file 51 fails by name with no request for it', async () => {
    const { adapter, calls } = load({ count: 51 });
    const answer = await adapter.checkInbound!(post());
    const arrival = answer.outcome === 'accepted' ? answer.arrivals?.[0] : undefined;
    if (arrival === undefined || 'gone' in arrival) throw new Error('no email arrived');
    const list = arrival.landing.fields['attachments'];
    if (!Array.isArray(list)) throw new Error('no attachments list');
    expect(list).toHaveLength(51);
    expect(list.map((entry) => entry.filename)).toEqual(Array.from({ length: 51 }, (_, i) => `f${i}.txt`));
    const refOf = (at: number): FileRef => ({ __brand: 'FileRef', name: 'f', source: { kind: 'owned', adapterType: 'resend', handle: list[at].key } }) as FileRef;
    const before = calls.length;
    await expect(adapter.resolveFileRef?.({ ref: refOf(49) })).resolves.toBeDefined();
    expect(calls.slice(before).filter((call) => call.includes('/attachments?'))).toHaveLength(1);
    const beforeLast = calls.length;
    await expect(adapter.resolveFileRef?.({ ref: refOf(50) })).rejects.toThrow(
      'resend: attachment 51 of email em_1 is past the 50 attachments this module reads for one email (the setting max_attachments_per_email), so nothing was requested.',
    );
    expect(calls).toHaveLength(beforeLast);
  });

  it('takes the limit from the setting: with 2, a third of three arrives and fails by name', async () => {
    const { adapter, calls } = load({ count: 3, settings: { max_attachments_per_email: '2' } });
    const answer = await adapter.checkInbound!(post());
    const arrival = answer.outcome === 'accepted' ? answer.arrivals?.[0] : undefined;
    if (arrival === undefined || 'gone' in arrival) throw new Error('no email arrived');
    const list = arrival.landing.fields['attachments'];
    if (!Array.isArray(list)) throw new Error('no attachments list');
    expect(list).toHaveLength(3);
    const ref = { __brand: 'FileRef', name: 'f', source: { kind: 'owned', adapterType: 'resend', handle: list[2].key } } as FileRef;
    const before = calls.length;
    await expect(adapter.resolveFileRef?.({ ref })).rejects.toThrow(/attachment 3 of email em_1 is past the 2 attachments/);
    expect(calls).toHaveLength(before);
  });

  it.each([['0'], ['-1'], ['many'], ['1.5'], ['']])('fails by name on the setting %j, and does not use the default', async (value) => {
    await expect(load({ count: 1, settings: { max_attachments_per_email: value } }).adapter.checkInbound!(post())).rejects.toThrow(/max_attachments_per_email/);
  });

  it('lists one page at the door and one to read a file, however many the email has', async () => {
    const { adapter, calls } = load({ count: 10000 });
    const answer = await adapter.checkInbound!(post());
    expect(answer.outcome).toBe('accepted');
    expect(listings(calls)).toHaveLength(100);
    expect(calls).toHaveLength(101);
    const ref = { __brand: 'FileRef', name: 'f', source: { kind: 'owned', adapterType: 'resend', handle: 'resend:em_1/a3' } } as FileRef;
    const before = listings(calls).length;
    await adapter.resolveFileRef?.({ ref });
    expect(listings(calls).length - before).toBe(1);
  });

  it('fails by name when the listing says more follows but its last entry gives nothing to continue from', async () => {
    const calls: string[] = [];
    const fetch: typeof globalThis.fetch = async (url) => {
      calls.push(String(url));
      if (!String(url).includes('/attachments?')) return new Response(JSON.stringify({ id: 'em_1', from: 'ada@example.com', to: ['in+k@lf.test'] }));
      return new Response(JSON.stringify({ data: [{ id: 'a0', filename: 'f.txt' }, { filename: 'g.txt' }], has_more: true }));
    };
    const credential: ModuleCredential = { name: 'resend', fields: async () => ({ apiKey: 're_1' }), update: async () => {} };
    const adapter = resendModule.create(
      lentContext({ tenant: 'team-1', credential, fetch, log: silent, files: { put: async () => ({ __brand: 'FileRef' as const }), read: async function* () {} }, kv: refusingKv('no kv'), validateResults: false, constructionArgs: {} }),
    );
    await expect(adapter.checkInbound!(post())).rejects.toThrow(/email em_1 says more follows/);
  });

  it('fails by name, and never keeps a short list, when the listing is still going after its page ceiling', async () => {
    const { adapter, calls } = load({ count: 100000, endless: true, perPage: 1, settings: { max_attachments_per_email: '100000' } });
    await expect(adapter.checkInbound!(post())).rejects.toThrow('resend: the attachment listing of email em_1 was still going after 100 pages, so it was cut off rather than kept short. Raise the setting attachment_pages (now 100) to read more.');
    expect(listings(calls)).toHaveLength(100);
  });
});

describe('attachment_pages', () => {
  it('given as 3, the listing is read for 3 pages and then fails naming the setting', async () => {
    const { adapter, calls } = load({ count: 100000, endless: true, perPage: 1, settings: { max_attachments_per_email: '100000', attachment_pages: '3' } });
    await expect(adapter.checkInbound!(post())).rejects.toThrow('was still going after 3 pages, so it was cut off rather than kept short. Raise the setting attachment_pages (now 3) to read more.');
    expect(listings(calls)).toHaveLength(3);
  });

  it.each(['0', '10001', '2.5', 'many'])('%j is refused by name', async (raw) => {
    const { adapter } = load({ count: 1, perPage: 1, settings: { attachment_pages: raw } });
    await expect(adapter.checkInbound!(post())).rejects.toThrow(`@lf/resend: the setting attachment_pages must be a whole number from 1 to 10000; it is ${JSON.stringify(raw)}.`);
  });
});
