// The module over a host context: what it declares, where the dev loop's fake
// takes it, and the key it fetches attachment bytes with. Every key comes
// from the connection's credential; nothing is read from the environment.

import type { CredentialFields, ModuleCredential } from 'module-kit';
import type { FileRef } from 'movement-engine/public/adapter';

import { loadedModule, moduleManifest, noCredential, refusingKv } from 'module-kit';
import { lentContext } from 'module-kit/in_process';

import { EMAIL_MANIFEST, resendModule } from '../index';

const lentNothing = { put: async (): Promise<FileRef> => ({ __brand: 'FileRef' }), read: async function* () {} };
const silent = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

function credential(fields: CredentialFields): ModuleCredential {
  return { name: 'resend', fields: async () => fields, update: async () => {} };
}

function load(input: { credential: ModuleCredential; baseUrlOverride?: string }) {
  const calls: Array<{ url: string; authorization: string | null }> = [];
  const fetch: typeof globalThis.fetch = async (url, init) => {
    const headers = new Headers(init?.headers);
    calls.push({ url: String(url), authorization: headers.get('authorization') });
    if (String(url).includes('/attachments?')) {
      return new Response(JSON.stringify({ data: [{ id: 'a1', filename: 'f.txt', download_url: 'https://dl.example/f' }], has_more: false }));
    }
    return new Response('bytes', { status: 200, headers: { 'content-type': 'text/plain' } });
  };
  const context = lentContext({
    tenant: 'team-1',
    credential: input.credential,
    fetch,
    log: silent,
    files: lentNothing,
    kv: refusingKv('no kv'),
    ...(input.baseUrlOverride !== undefined ? { baseUrlOverride: input.baseUrlOverride } : {}),
    validateResults: true,
  });
  return { adapter: resendModule.create(context), manifest: moduleManifest(loadedModule(resendModule, context)), calls };
}

const owned = (handle: string): { ref: FileRef } => ({
  ref: { __brand: 'FileRef', name: 'f', source: { kind: 'owned', adapterType: 'resend', handle } } as FileRef,
});

describe('@lf/resend', () => {
  it('declares the resend credential and that it checks its own inbound, by its own scheme only', () => {
    const { manifest } = load({ credential: credential({}) });
    expect(manifest.adapterType).toBe('resend');
    expect(manifest.credentials?.[0]?.name).toBe('resend');
    expect(manifest.credentials?.[0]?.fields?.map((f) => f.name)).toEqual(['apiKey', 'baseUrl']);
    expect(manifest.inbound).toEqual({ providerKey: 'resend', scheme: 'module' });
    expect(manifest.methods).toContain('checkInbound');
    expect(manifest).not.toHaveProperty('aliases');
    expect(manifest).not.toHaveProperty('configurationGap');
  });

  it('declares how a 0.12 keyed listen becomes its Emails edge', () => {
    const { manifest } = load({ credential: noCredential('resend') });
    expect(manifest).not.toHaveProperty('listenConfig');
    expect(manifest.listenSettingsBecome).toEqual({ path: ['Emails'], aliases: ['e'], paramFrom: 'Email', keys: { key: { hop: 0, field: 'Key', op: 'eq', absent: '', lowercase: true } } });
    expect(manifest.protocolMinor).toBe(6);
  });

  it('says where to send mail as the address set up at Resend, and names no deployment address', () => {
    const before = process.env.INBOUND_EMAIL_ADDRESS;
    process.env.INBOUND_EMAIL_ADDRESS = 'mail@deployment.example';
    try {
      const { manifest } = load({ credential: credential({}) });
      expect(EMAIL_MANIFEST.triggerExpectation).toMatch(/the address you set up at Resend, plus a key after a plus sign/);
      expect(JSON.stringify(EMAIL_MANIFEST)).not.toContain('deployment.example');
      expect(JSON.stringify(manifest)).not.toContain('deployment.example');
    } finally {
      if (before === undefined) delete process.env.INBOUND_EMAIL_ADDRESS;
      else process.env.INBOUND_EMAIL_ADDRESS = before;
    }
  });

  it('mints an attachment’s URL with the credential’s key, at the dev loop’s fake when there is one', async () => {
    const { adapter, calls } = load({ credential: credential({ apiKey: 're_1', baseUrl: 'https://resend.example' }), baseUrlOverride: 'http://fake' });
    await adapter.resolveFileRef?.(owned('resend:e1/a1'));
    expect(calls[0]).toEqual({ url: 'http://fake/emails/receiving/e1/attachments?limit=100', authorization: 'Bearer re_1' });
    // The key goes to the API and never to the download link.
    expect(calls[1]).toEqual({ url: 'https://dl.example/f', authorization: null });
  });

  it('mints at the credential’s base URL, else at Resend’s own API', async () => {
    const own = load({ credential: credential({ apiKey: 're_1', baseUrl: 'https://resend.example' }) });
    await own.adapter.resolveFileRef?.(owned('resend:e1/a1'));
    expect(own.calls[0]?.url).toBe('https://resend.example/emails/receiving/e1/attachments?limit=100');
    const plain = load({ credential: credential({ apiKey: 're_1' }) });
    await plain.adapter.resolveFileRef?.(owned('resend:e1/a1'));
    expect(plain.calls[0]?.url).toBe('https://api.resend.com/emails/receiving/e1/attachments?limit=100');
  });

  it('refuses by name, when the bytes are wanted, with no key in the credential, whatever the environment holds', async () => {
    const before = process.env.RESEND_API_KEY;
    process.env.RESEND_API_KEY = 're_from_env';
    try {
      const { adapter, calls } = load({ credential: noCredential('none') });
      await expect(adapter.resolveFileRef?.(owned('resend:e1/a1'))).rejects.toThrow(/no Resend API key/);
      expect(calls).toEqual([]);
    } finally {
      if (before === undefined) delete process.env.RESEND_API_KEY;
      else process.env.RESEND_API_KEY = before;
    }
  });

  it('refuses a handle Resend did not issue, a Mailgun storage URL among them, and fetches nothing', async () => {
    const { adapter, calls } = load({ credential: credential({ apiKey: 're_1' }) });
    await expect(adapter.resolveFileRef?.(owned('https://storage.mailgun.net/v3/domains/example.com/messages/m/attachments/0'))).rejects.toThrow(/not one its owner resend issued/);
    await expect(adapter.resolveFileRef?.(owned('report.pdf'))).rejects.toThrow(/not one its owner resend issued/);
    expect(calls).toEqual([]);
  });
});
