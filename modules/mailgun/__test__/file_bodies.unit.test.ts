// An attachment's bytes move through the host as a stream: the module answers a download with the storage link's
// response body and the size it states, and the kit stores it. The key goes only to an https link on a mailgun.net
// host under the credential's sending domain, or to the origin of a base address the user lent.

import type { FileRef } from 'engine-contracts';
import type { ModuleCredential } from 'module-kit';
import type { ResolvedFileSource } from 'module-kit/define';
import { refusingKv } from 'module-kit';
import { lentContext } from 'module-kit/in_process';

import { mailgunModule } from '../index';

const silent = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };
const KEY = 'key-secret-0123456789';
const STORED = 'https://storage-eu.api.mailgun.net/v3/domains/example.com/messages/m/attachments/0';
const AUTHORIZATION = `Basic ${btoa(`api:${KEY}`)}`;

interface Call {
  url: string;
  headers: Record<string, string>;
  redirect: string | undefined;
}

function headersOf(init: HeadersInit | undefined): Record<string, string> {
  const seen: Record<string, string> = {};
  new Headers(init).forEach((value, name) => {
    seen[name] = value;
  });
  return seen;
}

/** What the module answers, which the shared adapter's own type does not describe (it answers a Node stream). */
function isSource(answer: unknown): answer is ResolvedFileSource {
  return typeof answer === 'object' && answer !== null && 'source' in answer;
}

async function downloaded(adapter: ReturnType<typeof over>['adapter'], ref: FileRef): Promise<ResolvedFileSource> {
  const answer: unknown = await adapter.resolveFileRef?.({ ref });
  if (!isSource(answer)) throw new Error('the module answers resolveFileRef with a source');
  return answer;
}

function over(download: () => Response, options: { baseUrlOverride?: string } = {}) {
  const calls: Call[] = [];
  const fetch: typeof globalThis.fetch = async (url, init) => {
    calls.push({ url: String(url), headers: headersOf(init?.headers), redirect: init?.redirect });
    return download();
  };
  const credential: ModuleCredential = { name: 'mailgun', fields: async () => ({ apiKey: KEY, sendingDomain: 'example.com' }), update: async () => {} };
  const adapter = mailgunModule.create(
    lentContext({
      tenant: 'team-1',
      credential,
      fetch,
      log: silent,
      files: { put: async () => ({ __brand: 'FileRef' as const }), read: async function* () {} },
      kv: refusingKv('no kv'),
      ...(options.baseUrlOverride !== undefined ? { baseUrlOverride: options.baseUrlOverride } : {}),
      validateResults: false,
    }),
  );
  return { adapter, calls };
}

const attachment = (handle: string, size?: number): FileRef => ({
  __brand: 'FileRef',
  name: 'f.txt',
  ...(size !== undefined ? { size } : {}),
  source: { kind: 'owned', adapterType: 'mailgun', handle },
} as FileRef);

async function bytesOf(source: AsyncIterable<Uint8Array> | ReadableStream<Uint8Array> | Uint8Array): Promise<string> {
  if (source instanceof Uint8Array) return new TextDecoder().decode(source);
  let text = '';
  const decoder = new TextDecoder();
  for await (const chunk of source as AsyncIterable<Uint8Array>) text += decoder.decode(chunk, { stream: true });
  return text;
}

describe('an attachment download', () => {
  it('answers the storage link’s body with the length it states and its type, asking with the key and no redirect following', async () => {
    const { adapter, calls } = over(() => new Response('hello bytes', { headers: { 'content-type': 'text/plain', 'content-length': '11' } }));
    const answer = await downloaded(adapter, attachment(STORED));
    expect(await bytesOf(answer.source)).toBe('hello bytes');
    expect(answer.size).toBe(11);
    expect(answer.contentType).toBe('text/plain');
    expect(calls).toEqual([{ url: STORED, headers: { authorization: AUTHORIZATION }, redirect: 'manual' }]);
  });

  it('takes the size from the file value when the link states none', async () => {
    const { adapter } = over(() => new Response('abc'));
    expect((await downloaded(adapter, attachment(STORED, 3))).size).toBe(3);
  });

  it('sends the key to the origin of a base address a user lent, over http, and to no other origin', async () => {
    const lent = 'http://127.0.0.1:9';
    const { adapter, calls } = over(() => new Response('x'), { baseUrlOverride: lent });
    await downloaded(adapter, attachment(`${lent}/v3/domains/example.com/messages/m/attachments/0`));
    expect(calls[0]?.headers['authorization']).toBe(AUTHORIZATION);
    await expect(adapter.resolveFileRef?.({ ref: attachment('http://127.0.0.1:10/v3/domains/example.com/messages/m/attachments/0') })).rejects.toThrow(/not one its owner mailgun issued/);
    expect(calls).toHaveLength(1);
  });

  it('never sends the key to a host that is not Mailgun’s or the lent one', async () => {
    const { adapter, calls } = over(() => new Response('x'));
    for (const handle of ['https://files.example/v3/domains/example.com/m', 'https://evilmailgun.net/v3/domains/example.com/m', 'https://mailgun.net.evil.example/v3/domains/example.com/m']) {
      await expect(adapter.resolveFileRef?.({ ref: attachment(handle) })).rejects.toThrow(/not one its owner mailgun issued/);
    }
    expect(calls).toEqual([]);
  });

  it('fails by name, before any request, on a Mailgun link that is not https or has user info in it', async () => {
    const { adapter, calls } = over(() => new Response('x'));
    await expect(adapter.resolveFileRef?.({ ref: attachment('http://storage.mailgun.net/v3/domains/example.com/messages/m/attachments/0?sig=SECRET') })).rejects.toThrow(
      'mailgun: the attachment at storage.mailgun.net/v3/domains/example.com/messages/m/attachments/0 has a link that is not https (or has user info in it), so nothing was requested. This module fetches an attachment only over https.',
    );
    await expect(adapter.resolveFileRef?.({ ref: attachment('https://user:pw@storage.mailgun.net/v3/domains/example.com/m') })).rejects.toThrow(/not https \(or has user info in it\)/);
    expect(calls).toEqual([]);
  });

  it('fails by name on a 404 and on a redirect, naming the host and path and never the query', async () => {
    const gone = over(() => new Response('no', { status: 404 }));
    const failure = await gone.adapter.resolveFileRef?.({ ref: attachment(`${STORED}?sig=SECRET`) }).catch((e: unknown) => e);
    expect(String(failure)).toContain('mailgun: the download of the attachment at storage-eu.api.mailgun.net/v3/domains/example.com/messages/m/attachments/0 failed (status 404).');
    expect(String(failure)).not.toContain('SECRET');
    const moved = over(() => new Response(null, { status: 302, headers: { location: 'https://elsewhere.example/f' } }));
    await expect(moved.adapter.resolveFileRef?.({ ref: attachment(STORED) })).rejects.toThrow('answered 302, a redirect this module does not follow.');
    expect(moved.calls.filter((c) => c.url.includes('elsewhere'))).toEqual([]);
  });
});

describe('the key goes to a stored attachment of the sending domain, and to no other path', () => {
  const under = (path: string) => `https://storage.mailgun.net${path}`;

  it.each([
    ['the credentials list of the domain', '/v3/domains/example.com/credentials'],
    ['a domain path with no stored message', '/v3/domains/example.com/'],
    ['another domain with the right shape', '/v3/domains/other.com/messages/m/attachments/0'],
    ['a message with no attachment index', '/v3/domains/example.com/messages/m/attachments'],
    ['an attachment index that is not a number', '/v3/domains/example.com/messages/m/attachments/x'],
    ['a longer path after the index', '/v3/domains/example.com/messages/m/attachments/0/more'],
    ['an empty message key', '/v3/domains/example.com/messages//attachments/0'],
    ['a different word where messages stands', '/v3/domains/example.com/events/m/attachments/0'],
  ])('refuses %s by name, and makes no request', async (_what, path) => {
    const { adapter, calls } = over(() => new Response('x'));
    await expect(adapter.resolveFileRef?.({ ref: attachment(under(path)) })).rejects.toThrow(/refusing to fetch the attachment at storage\.mailgun\.net.*stored attachment of the credential’s sending domain/);
    expect(calls).toEqual([]);
  });

  it('fetches the right shape of the right domain', async () => {
    const { adapter, calls } = over(() => new Response('x'));
    await downloaded(adapter, attachment(under('/v3/domains/EXAMPLE.com/messages/m.k-1/attachments/12')));
    expect(calls).toHaveLength(1);
  });
});

describe('the key is kept off every other address a Mailgun link can spell', () => {
  it('refuses a Mailgun link on another port by name, before any request', async () => {
    const { adapter, calls } = over(() => new Response('x'));
    await expect(adapter.resolveFileRef?.({ ref: attachment('https://storage.mailgun.net:8443/v3/domains/example.com/messages/m/attachments/0') })).rejects.toThrow(
      'mailgun: the attachment at storage.mailgun.net:8443/v3/domains/example.com/messages/m/attachments/0 has a link on port 8443, so nothing was requested. This module fetches an attachment only on the https port.',
    );
    expect(calls).toEqual([]);
  });

  it('takes the https port spelled out, and a host in upper case, as the same address', async () => {
    const { adapter, calls } = over(() => new Response('x'));
    await downloaded(adapter, attachment('https://STORAGE.mailgun.net:443/v3/domains/example.com/messages/m/attachments/0'));
    expect(calls[0]?.url).toBe('https://storage.mailgun.net/v3/domains/example.com/messages/m/attachments/0');
  });

  it('refuses a host with a trailing dot, which is not a mailgun.net host to this module', async () => {
    const { adapter, calls } = over(() => new Response('x'));
    await expect(adapter.resolveFileRef?.({ ref: attachment('https://storage.mailgun.net./v3/domains/example.com/messages/m/attachments/0') })).rejects.toThrow(/not one its owner mailgun issued/);
    expect(calls).toEqual([]);
  });

  it('sends no key with no sendingDomain in the credential, and says so', async () => {
    const calls: string[] = [];
    const credential: ModuleCredential = { name: 'mailgun', fields: async () => ({ apiKey: KEY }), update: async () => {} };
    const adapter = mailgunModule.create(
      lentContext({ tenant: 'team-1', credential, fetch: async (url) => { calls.push(String(url)); return new Response('x'); }, log: silent, files: { put: async () => ({ __brand: 'FileRef' as const }), read: async function* () {} }, kv: refusingKv('no kv'), validateResults: false }),
    );
    await expect(adapter.resolveFileRef?.({ ref: attachment(STORED) })).rejects.toThrow('mailgun: the credential names no sendingDomain, so no attachment is fetched.');
    expect(calls).toEqual([]);
  });
});

