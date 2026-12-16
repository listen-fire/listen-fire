// A Slack file's bytes move through the host as a stream. A download is
// `files.info`, then the private link with the bot token, and answers the
// link's body with the size and type `files.info` states; the kit stores it.
// The success tests run the module over a Slack stand-in on loopback and a
// stand-in for the host's files; the refusal tests give the module a scripted
// fetch, so a refusal is seen with the requests it did not make.

import { readFileSync } from 'node:fs';
import { join } from 'node:path';

import { expectNoSecrets, hostFiles, LINK_SECRET, logging, moduleOver, pattern, sha256Of, slackFile, slackStandIn, textsOf, TOKEN, type Adapter, type HostFiles, type Slack } from './stand_in';

jest.setTimeout(60_000);

let slack: Slack;
beforeEach(async () => {
  slack = await slackStandIn();
});
afterEach(async () => slack.stop());

/** Runs what the module does with the file to its end: the answer, then the host storing it. */
async function downloadedAndStored(adapter: Adapter, host: HostFiles, id: string): Promise<{ answer?: Awaited<ReturnType<NonNullable<Adapter['resolveFileRef']>>>; error?: unknown }> {
  try {
    const answer = await adapter.resolveFileRef?.({ ref: slackFile(id) });
    if (answer === undefined) throw new Error('the module answers resolveFileRef');
    await host.files.put(answer.source, { name: `${id}.pdf`, contentType: answer.contentType ?? 'application/octet-stream', ...(answer.size === undefined ? {} : { size: answer.size }) });
    return { answer };
  } catch (error) {
    return { error };
  }
}

describe('a file read from Slack', () => {
  it.each([
    ['a small file', 1_234],
    ['a file of 16 MiB', 16 * 1024 * 1024],
  ])('of %s is read by its id and stored by the host with the same bytes', async (_name, total) => {
    slack.files.set('F1', { name: 'deck.pdf', mimetype: 'application/pdf', size: total, total });
    const host = hostFiles();
    const adapter = moduleOver({ base: slack.api, files: host.files, logged: logging() });

    const answer = await adapter.resolveFileRef?.({ ref: slackFile('F1') });
    if (answer === undefined) throw new Error('the module answers resolveFileRef');
    expect(answer.size).toBe(total);
    expect(answer.contentType).toBe('application/pdf');
    // The answer holds the body to store and the file's facts, and no link for the host to fetch.
    expect(Object.keys(answer).sort()).toEqual(['contentType', 'size', 'source']);

    const stored = await host.files.put(answer.source, { name: 'deck.pdf', contentType: 'application/pdf', size: answer.size ?? 0 });
    expect(host.putSources[0]).toBe(answer.source);
    expect(sha256Of(host.stored.get(stored.source !== undefined && 'handle' in stored.source ? stored.source.handle : '') ?? [])).toBe(sha256Of(pattern(total)));
  });

  it('is described by id, and the link it names is fetched, each with the token and nowhere else', async () => {
    slack.files.set('F1', { name: 'deck.pdf', mimetype: 'application/pdf', size: 10, total: 10 });
    const host = hostFiles();
    await downloadedAndStored(moduleOver({ base: slack.api, files: host.files, logged: logging() }), host, 'F1');
    expect(slack.requests.map((request) => [request.method, request.url.split('?')[0], request.authorization])).toEqual([
      ['POST', '/api/files.info', `Bearer ${TOKEN}`],
      ['GET', '/files-pri/T1-F1/deck.pdf', `Bearer ${TOKEN}`],
    ]);
  });

  it('whose link answers a sign in page in place of the file fails by name and stores nothing', async () => {
    slack.files.set('F1', { name: 'deck.pdf', mimetype: 'application/pdf', size: 1_000, total: 1_000, mode: 'html' });
    const host = hostFiles();
    const logged = logging();
    const outcome = await downloadedAndStored(moduleOver({ base: slack.api, files: host.files, logged }), host, 'F1');
    const message = outcome.error instanceof Error ? outcome.error.message : '';
    expect(message).toContain('slack: file F1');
    expect(message).toContain('HTML page');
    expect(message).toContain('files:read');
    expect(host.putSources).toEqual([]);
    expect(host.stored.size).toBe(0);
    expectNoSecrets([...textsOf(outcome.error), ...logged.lines]);
  });

  it('is allowed to be an HTML file when files.info says it is one', async () => {
    slack.files.set('F1', { name: 'page.html', mimetype: 'text/html', size: 9, total: 9 });
    const host = hostFiles();
    const outcome = await downloadedAndStored(moduleOver({ base: slack.api, files: host.files, logged: logging() }), host, 'F1');
    expect(outcome.error).toBeUndefined();
    expect(outcome.answer?.contentType).toContain('text/html');
  });

  it('whose link declares fewer bytes than files.info states fails by name and stores nothing', async () => {
    slack.files.set('F1', { name: 'deck.pdf', mimetype: 'application/pdf', size: 1_000, total: 600 });
    const host = hostFiles();
    const outcome = await downloadedAndStored(moduleOver({ base: slack.api, files: host.files, logged: logging() }), host, 'F1');
    const message = outcome.error instanceof Error ? outcome.error.message : '';
    expect(message).toContain('slack: file F1');
    expect(message).toContain('1000 bytes');
    expect(message).toContain('600');
    expect(host.putSources).toEqual([]);
  });

  it('cut short while it is read fails by name, with the file and the count, and nothing is stored', async () => {
    slack.files.set('F1', { name: 'deck.pdf', mimetype: 'application/pdf', size: 3_000_000, total: 3_000_000, mode: 'cut' });
    const host = hostFiles();
    const logged = logging();
    const outcome = await downloadedAndStored(moduleOver({ base: slack.api, files: host.files, logged }), host, 'F1');
    expect(outcome.error).toBeInstanceOf(Error);
    expect(host.stored.size).toBe(0);
    expect(textsOf(outcome.error).join('\n')).toContain('F1');
    expectNoSecrets([...textsOf(outcome.error), ...logged.lines]);
  });

  it('whose body is longer than files.info states fails by name and stores nothing', async () => {
    slack.files.set('F1', { name: 'deck.pdf', mimetype: 'application/pdf', size: 100, total: 100 });
    const host = hostFiles();
    const adapter = moduleOver({
      base: slack.api,
      files: host.files,
      logged: logging(),
      fetchImpl: async (input, init) => {
        const answer = await fetch(input, init);
        // A server that declares nothing and sends more than the file holds.
        return String(input).includes('/files-pri/') ? new Response(new Uint8Array(150), { headers: { 'content-type': 'application/pdf' } }) : answer;
      },
    });
    const outcome = await downloadedAndStored(adapter, host, 'F1');
    expect(textsOf(outcome.error).join('\n')).toContain('F1');
    expect(host.stored.size).toBe(0);
  });

  it('asks for its link without following a redirect, and refuses one by name with no second request', async () => {
    const requests: Array<{ url: string; redirect: RequestRedirect | undefined; authorization: string | null }> = [];
    const fetchImpl: typeof fetch = async (input, init) => {
      const url = String(input);
      requests.push({ url, redirect: init?.redirect, authorization: new Headers(init?.headers).get('authorization') });
      if (url.endsWith('/files.info')) return Response.json({ ok: true, file: { id: 'F1', size: 10, mimetype: 'application/pdf', url_private_download: `https://files.slack.com/files-pri/T1-F1/deck.pdf?t=${LINK_SECRET}` } });
      return new Response(null, { status: 302, headers: { location: 'https://cdn.example/F1' } });
    };
    const host = hostFiles();
    const logged = logging();
    const outcome = await downloadedAndStored(moduleOver({ base: 'https://slack.com/api/', files: host.files, logged, fetchImpl }), host, 'F1');
    expect(requests.map((request) => [request.url, request.redirect])).toEqual([
      ['https://slack.com/api/files.info', undefined],
      [`https://files.slack.com/files-pri/T1-F1/deck.pdf?t=${LINK_SECRET}`, 'manual'],
    ]);
    expect(outcome.error instanceof Error ? outcome.error.message : '').toContain('answered 302, a redirect this module does not follow');
    expectNoSecrets([...textsOf(outcome.error), ...logged.lines]);
  });

  it.each([
    ['http on the declared host', 'http://files.slack.com/files-pri/T1-F1/deck.pdf', 'files.slack.com'],
    ['another port on the declared host', 'https://files.slack.com:8443/files-pri/T1-F1/deck.pdf', 'files.slack.com:8443'],
    ['user info before another host', 'https://files.slack.com@other.example/files-pri/T1-F1/deck.pdf', 'other.example'],
    ['user info on the declared host', 'https://user:pw@files.slack.com/files-pri/T1-F1/deck.pdf', 'files.slack.com'],
    ['a host that only starts with the declared one', 'https://files.slack.com.other.example/files-pri/T1-F1/deck.pdf', 'files.slack.com.other.example'],
    ['a host that only ends with the declared one', 'https://evilfiles.slack.com/files-pri/T1-F1/deck.pdf', 'evilfiles.slack.com'],
    ['a subdomain of the declared host', 'https://x.files.slack.com/files-pri/T1-F1/deck.pdf', 'x.files.slack.com'],
    ['the declared host with a trailing dot', 'https://files.slack.com./files-pri/T1-F1/deck.pdf', 'files.slack.com.'],
    ['another host', 'https://elsewhere.example/files-pri/T1-F1/deck.pdf', 'elsewhere.example'],
  ])('is refused when its link is %s, with no request beyond files.info and no token or link in any text', async (_name, link, named) => {
    const requests: string[] = [];
    const fetchImpl: typeof fetch = async (input) => {
      requests.push(String(input));
      return Response.json({ ok: true, file: { id: 'F1', size: 10, mimetype: 'application/pdf', url_private_download: `${link}?t=${LINK_SECRET}` } });
    };
    const host = hostFiles();
    const logged = logging();
    const outcome = await downloadedAndStored(moduleOver({ base: 'https://slack.com/api/', files: host.files, logged, fetchImpl }), host, 'F1');
    expect(requests).toEqual(['https://slack.com/api/files.info']);
    const message = outcome.error instanceof Error ? outcome.error.message : '';
    expect(message).toContain(named);
    expect(message).toContain('does not send the bot token to');
    expectNoSecrets([...textsOf(outcome.error), ...logged.lines]);
  });

  it('is fetched from the origin of the API base URL it was given, which is where a fake or a user\'s own base URL serves it', async () => {
    slack.files.set('F1', { name: 'deck.pdf', mimetype: 'application/pdf', size: 10, total: 10 });
    const host = hostFiles();
    const outcome = await downloadedAndStored(moduleOver({ base: slack.api, files: host.files, logged: logging() }), host, 'F1');
    expect(outcome.error).toBeUndefined();
  });
});

describe('a download that fails never says the token or the link', () => {
  it.each([
    [404, 'answered 404'],
    [500, 'after 4 attempts'],
  ])('with a %s from the link, whose body quotes the request', async (status, said) => {
    slack.files.set('F1', { name: 'deck.pdf', mimetype: 'application/pdf', size: 10, total: 10 });
    slack.linkStatus = status;
    const host = hostFiles();
    const logged = logging();
    const outcome = await downloadedAndStored(moduleOver({ base: slack.api, files: host.files, logged }), host, 'F1');
    const texts = textsOf(outcome.error);
    expect(texts.join('\n')).toContain(said);
    expect(texts.join('\n')).toContain('F1');
    expectNoSecrets([...texts, ...logged.lines]);
  });

  it('with the token refused says which credential to reconnect', async () => {
    slack.files.set('F1', { name: 'deck.pdf', mimetype: 'application/pdf', size: 10, total: 10 });
    slack.linkStatus = 401;
    const host = hostFiles();
    const outcome = await downloadedAndStored(moduleOver({ base: slack.api, files: host.files, logged: logging() }), host, 'F1');
    expect(outcome.error instanceof Error ? outcome.error.message : '').toContain('reconnect the @lf/slack credential');
  });
});

describe('the code that moves a file', () => {
  const root = join(__dirname, '..');
  const read = (name: string) => readFileSync(join(root, name), 'utf8');
  const uploadCode = () => {
    const source = read('write.ts');
    const from = source.indexOf('async function uploadFileMessage');
    return source.slice(from, source.indexOf('\n}\n', from));
  };

  it('collects no body: the download and the upload never read one whole', () => {
    for (const code of [read('file_bodies.ts'), uploadCode()]) {
      for (const collecting of ['.text(', '.blob(', '.bytes(', '.arrayBuffer(', 'Buffer.concat', '.formData(', 'Buffer.from(']) {
        expect(code).not.toContain(collecting);
      }
    }
  });

  it('holds no Node file code: no stream, no Buffer, no readable', () => {
    for (const name of ['adapter.ts', 'write.ts', 'slack_module.ts', 'index.ts', 'component.ts', 'file_bodies.ts', 'secret_text.ts']) {
      const code = read(name);
      expect(code).not.toContain("from 'node:stream'");
      expect(code).not.toContain('Buffer');
      expect(code).not.toContain('Readable');
    }
  });
});
