// The module over a host context: what it declares, and the key it fetches
// attachment bytes with, sent only to a storage URL of the credential's
// sending domain. Every key comes from the connection's credential; nothing
// is read from the environment.

import { createHmac } from 'node:crypto';

import type { CredentialFields, ModuleCredential } from 'module-kit';
import type { FileRef } from 'movement-engine/public/adapter';

import { loadedModule, moduleManifest, noCredential, refusingKv } from 'module-kit';
import { lentContext } from 'module-kit/in_process';

import { EMAIL_MANIFEST, mailgunModule } from '../index';

const lentNothing = { put: async (): Promise<FileRef> => ({ __brand: 'FileRef' }), read: async function* () {} };
const silent = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

function credential(fields: CredentialFields): ModuleCredential {
  return { name: 'mailgun', fields: async () => fields, update: async () => {} };
}

function load(input: { credential: ModuleCredential }) {
  const calls: Array<{ url: string; authorization: string | null }> = [];
  const fetch: typeof globalThis.fetch = async (url, init) => {
    const headers = new Headers(init?.headers);
    calls.push({ url: String(url), authorization: headers.get('authorization') });
    return new Response('bytes', { status: 200, headers: { 'content-type': 'text/plain' } });
  };
  const context = lentContext({
    tenant: 'team-1',
    credential: input.credential,
    fetch,
    log: silent,
    files: lentNothing,
    kv: refusingKv('no kv'),
    validateResults: true,
  });
  return { adapter: mailgunModule.create(context), manifest: moduleManifest(loadedModule(mailgunModule, context)), calls };
}

const owned = (handle: string): { ref: FileRef } => ({
  ref: { __brand: 'FileRef', name: 'f', source: { kind: 'owned', adapterType: 'mailgun', handle } } as FileRef,
});

const STORED = 'https://storage.mailgun.net/v3/domains/example.com/messages/m/attachments/0';

describe('@lf/mailgun', () => {
  it('declares the mailgun credential and that it checks its own inbound, keeping no signing field of a post', () => {
    const { manifest } = load({ credential: credential({}) });
    expect(manifest.adapterType).toBe('mailgun');
    expect(manifest.credentials?.[0]?.name).toBe('mailgun');
    expect(manifest.credentials?.[0]?.fields?.map((f) => f.name)).toEqual(['apiKey', 'sendingDomain']);
    expect(manifest.inbound).toEqual({ providerKey: 'mailgun', scheme: 'module', redactFields: ['token', 'timestamp', 'signature'] });
    expect(manifest.methods).toContain('checkInbound');
    expect(manifest).not.toHaveProperty('aliases');
    expect(manifest).not.toHaveProperty('configurationGap');
  });

  it('declares how a 0.12 keyed listen becomes its Emails edge, and a credential a host may leave out', () => {
    const { manifest } = load({ credential: noCredential('mailgun') });
    expect(manifest).not.toHaveProperty('listenConfig');
    expect(manifest.listenSettingsBecome).toEqual({ path: ['Emails'], aliases: ['e'], paramFrom: 'Email', keys: { key: { hop: 0, field: 'Key', op: 'eq', absent: '', lowercase: true } } });
    expect(manifest.protocolMinor).toBe(6);
    expect(manifest.credentials?.every((c) => c.fields?.every((f) => f.optional === true))).toBe(true);
  });

  it('says where to send mail as the address set up at Mailgun, and names no deployment address', () => {
    const before = process.env.INBOUND_EMAIL_ADDRESS;
    process.env.INBOUND_EMAIL_ADDRESS = 'mail@deployment.example';
    try {
      const { manifest } = load({ credential: credential({}) });
      expect(EMAIL_MANIFEST.triggerExpectation).toMatch(/the address you set up at Mailgun, plus a key after a plus sign/);
      expect(JSON.stringify(EMAIL_MANIFEST)).not.toContain('deployment.example');
      expect(JSON.stringify(manifest)).not.toContain('deployment.example');
    } finally {
      if (before === undefined) delete process.env.INBOUND_EMAIL_ADDRESS;
      else process.env.INBOUND_EMAIL_ADDRESS = before;
    }
  });

  it('sends the key only to a storage URL of the credential’s sending domain', async () => {
    const { adapter, calls } = load({ credential: credential({ apiKey: 'k', sendingDomain: 'example.com' }) });
    await adapter.resolveFileRef?.(owned(STORED));
    expect(calls[0]).toEqual({ url: STORED, authorization: `Basic ${Buffer.from('api:k').toString('base64')}` });
    await expect(adapter.resolveFileRef?.(owned('https://storage.mailgun.net/v3/domains/other.com/messages/m/attachments/0'))).rejects.toThrow(/sending domain/);
    await expect(adapter.resolveFileRef?.(owned('https://storage.mailgun.net/v3/domains/example.com/..%2fother.com/m'))).rejects.toThrow(/sending domain/);
    await expect(adapter.resolveFileRef?.(owned('http://storage.mailgun.net/v3/domains/example.com/messages/m/attachments/0'))).rejects.toThrow();
    expect(calls).toHaveLength(1);
  });

  it('spells the Basic auth header as @lf/email 0.14.1 did, for a key of any characters', async () => {
    for (const key of ['key-0123456789abcdef', 'clé-ünïcode-🔑', 'a']) {
      const { adapter, calls } = load({ credential: credential({ apiKey: key, sendingDomain: 'example.com' }) });
      await adapter.resolveFileRef?.(owned(STORED));
      expect(calls[0]?.authorization).toBe(`Basic ${Buffer.from(`api:${key}`).toString('base64')}`);
    }
  });

  it('refuses by name, when the bytes are wanted, with no key or no domain in the credential, whatever the environment holds', async () => {
    const before = process.env.MAILGUN_API_KEY;
    process.env.MAILGUN_API_KEY = 'from-env';
    try {
      const keyless = load({ credential: credential({ sendingDomain: 'example.com' }) });
      await expect(keyless.adapter.resolveFileRef?.(owned(STORED))).rejects.toThrow(/no Mailgun API key/);
      const domainless = load({ credential: credential({ apiKey: 'k' }) });
      await expect(domainless.adapter.resolveFileRef?.(owned(STORED))).rejects.toThrow('mailgun: the credential names no sendingDomain, so no attachment is fetched.');
      const none = load({ credential: noCredential('none') });
      await expect(none.adapter.resolveFileRef?.(owned(STORED))).rejects.toThrow('mailgun: the credential names no sendingDomain, so no attachment is fetched.');
      expect([...keyless.calls, ...domainless.calls, ...none.calls]).toEqual([]);
    } finally {
      if (before === undefined) delete process.env.MAILGUN_API_KEY;
      else process.env.MAILGUN_API_KEY = before;
    }
  });

  it('refuses a handle Mailgun did not issue, a Resend id pair among them, and fetches nothing', async () => {
    const { adapter, calls } = load({ credential: credential({ apiKey: 'k', sendingDomain: 'example.com' }) });
    await expect(adapter.resolveFileRef?.(owned('resend:e1/a1'))).rejects.toThrow(/not one its owner mailgun issued/);
    await expect(adapter.resolveFileRef?.(owned('https://evilmailgun.net/v3/domains/example.com/x'))).rejects.toThrow(/not one its owner mailgun issued/);
    expect(calls).toEqual([]);
  });
});

describe('a replay of one signed delivery with another body', () => {
  it('cannot make the module send the key to a path that is not a stored attachment', async () => {
    const { adapter, calls } = load({ credential: credential({ apiKey: 'k', sendingDomain: 'example.com' }) });
    const secret = 'signing-key';
    const timestamp = String(Math.floor(Date.now() / 1000));
    const signature = createHmac('sha256', secret).update(`${timestamp}tok-1`).digest('hex');
    const link = 'https://storage.mailgun.net/v3/domains/example.com/credentials';
    const body = new URLSearchParams({
      sender: 'ada@example.com',
      recipient: 'in+k@lf.test',
      subject: 'Not what Mailgun sent',
      'Message-Id': '<m-9@example.com>',
      attachments: JSON.stringify([{ url: link, name: 'x.txt', 'content-type': 'text/plain', size: 1 }]),
      timestamp,
      token: 'tok-1',
      signature,
    }).toString();
    const answer = await adapter.checkInbound!({
      request: { method: 'POST', path: '/mail', query: '', headers: {}, body: Buffer.from(body).toString('base64') },
      secret,
    });
    expect(answer.outcome).toBe('accepted');
    await expect(adapter.resolveFileRef?.(owned(link))).rejects.toThrow(/refusing to fetch the attachment at storage\.mailgun\.net\/v3\/domains\/example\.com\/credentials/);
    expect(calls).toEqual([]);
  });
});

describe('an attachment the post listed with no link', () => {
  it('fails by name when read, and makes no request', async () => {
    const { adapter, calls } = load({ credential: credential({ apiKey: 'k', sendingDomain: 'example.com' }) });
    await expect(adapter.resolveFileRef?.(owned('mailgun:no-link'))).rejects.toThrow('mailgun: the post listed this attachment with no link, so there is nothing to fetch.');
    expect(calls).toEqual([]);
  });
});

describe('an attachment the post listed as something that is not an entry', () => {
  it('fails by name when read, and makes no request', async () => {
    const { adapter, calls } = load({ credential: credential({ apiKey: 'k', sendingDomain: 'example.com' }) });
    await expect(adapter.resolveFileRef?.(owned('mailgun:not-an-object'))).rejects.toThrow('mailgun: the post listed this attachment as something that is not an attachment entry (an object with a link), so there is nothing to fetch.');
    expect(calls).toEqual([]);
  });
});
