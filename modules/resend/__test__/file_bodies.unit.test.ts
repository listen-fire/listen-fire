// An attachment's bytes move through the host as a stream: the module answers a download with the link's response
// body and the size the link states, and the kit stores it. The listing is read with the key; the download link,
// which Resend does not document a host for, is fetched with no header at all.

import type { FileRef } from 'engine-contracts';
import type { ModuleCredential } from 'module-kit';
import type { ResolvedFileSource } from 'module-kit/define';
import { refusingKv } from 'module-kit';
import { lentContext } from 'module-kit/in_process';

import { resendModule } from '../index';

const silent = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };
const KEY = 're_secret_key';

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

/** Resend's listing names `link` for attachment a1; the link answers `download`. */
function over(link: string, download: () => Response, options: { baseUrlOverride?: string } = {}) {
  const calls: Call[] = [];
  const fetch: typeof globalThis.fetch = async (url, init) => {
    calls.push({ url: String(url), headers: headersOf(init?.headers), redirect: init?.redirect });
    if (String(url).includes('/attachments?')) return new Response(JSON.stringify({ data: [{ id: 'a1', filename: 'f.txt', download_url: link }], has_more: false }));
    return download();
  };
  const credential: ModuleCredential = { name: 'resend', fields: async () => ({ apiKey: KEY }), update: async () => {} };
  const adapter = resendModule.create(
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

const attachment = (size?: number): FileRef => ({
  __brand: 'FileRef',
  name: 'f.txt',
  ...(size !== undefined ? { size } : {}),
  source: { kind: 'owned', adapterType: 'resend', handle: 'resend:e1/a1' },
} as FileRef);

async function bytesOf(source: AsyncIterable<Uint8Array> | ReadableStream<Uint8Array> | Uint8Array): Promise<string> {
  if (source instanceof Uint8Array) return new TextDecoder().decode(source);
  let text = '';
  const decoder = new TextDecoder();
  for await (const chunk of source as AsyncIterable<Uint8Array>) text += decoder.decode(chunk, { stream: true });
  return text;
}

describe('an attachment download', () => {
  it('answers the link’s body with the length it states and its type, and sends the link no header', async () => {
    const { adapter, calls } = over('https://files.example/f', () => new Response('hello bytes', { headers: { 'content-type': 'text/plain', 'content-length': '11' } }));
    const answer = await downloaded(adapter, attachment());
    expect(await bytesOf(answer.source)).toBe('hello bytes');
    expect(answer.size).toBe(11);
    expect(answer.contentType).toBe('text/plain');
    expect(calls[0]?.headers['authorization']).toBe(`Bearer ${KEY}`);
    expect(calls[1]).toEqual({ url: 'https://files.example/f', headers: {}, redirect: 'manual' });
  });

  it('takes the size from the file value when the link states none', async () => {
    const { adapter } = over('https://files.example/f', () => new Response('abc'));
    expect((await downloaded(adapter, attachment(3))).size).toBe(3);
  });

  it('fetches a link on the API base address’s own origin even when it is not https, and sends it no key', async () => {
    const { adapter, calls } = over('http://127.0.0.1:9/resend/_attachments/e1/a1', () => new Response('x'), { baseUrlOverride: 'http://127.0.0.1:9/resend' });
    await downloaded(adapter, attachment());
    expect(calls[1]).toEqual({ url: 'http://127.0.0.1:9/resend/_attachments/e1/a1', headers: {}, redirect: 'manual' });
  });

  it('fails by name, before any request to it, on a link that is not https', async () => {
    const { adapter, calls } = over('http://files.example/f?sig=SECRET', () => new Response('x'));
    await expect(adapter.resolveFileRef?.({ ref: attachment() })).rejects.toThrow(
      'resend: Resend attachment a1 of email e1 has a download link on http://files.example that is not https (or has user info in it), so nothing was requested. This module fetches a download link only over https.',
    );
    expect(calls).toHaveLength(1);
  });

  it('fails by name on a link with user info in it, and on one that is not a web address', async () => {
    const withUser = over('https://user:pw@files.example/f', () => new Response('x'));
    await expect(withUser.adapter.resolveFileRef?.({ ref: attachment() })).rejects.toThrow(/not https \(or has user info in it\)/);
    const nonsense = over('not a link', () => new Response('x'));
    await expect(nonsense.adapter.resolveFileRef?.({ ref: attachment() })).rejects.toThrow(/has a download link that is not a web address/);
    expect(withUser.calls).toHaveLength(1);
    expect(nonsense.calls).toHaveLength(1);
  });

  it('fails by name on a 404 and on a redirect, naming the host and never the link’s query', async () => {
    const gone = over('https://files.example/f?sig=SECRET', () => new Response('no', { status: 404 }));
    const failure = await gone.adapter.resolveFileRef?.({ ref: attachment() }).catch((e: unknown) => e);
    expect(String(failure)).toContain('resend: the download of Resend attachment a1 of email e1 from files.example failed (status 404).');
    expect(String(failure)).not.toContain('SECRET');
    const moved = over('https://files.example/f', () => new Response(null, { status: 302, headers: { location: 'https://elsewhere.example/f' } }));
    await expect(moved.adapter.resolveFileRef?.({ ref: attachment() })).rejects.toThrow(
      'resend: the download of Resend attachment a1 of email e1 from files.example answered 302, a redirect this module does not follow.',
    );
    expect(moved.calls.filter((c) => c.url.includes('elsewhere'))).toEqual([]);
  });
});
