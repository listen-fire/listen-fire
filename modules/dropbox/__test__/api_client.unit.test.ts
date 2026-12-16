// What the client sends again after a failure, and what it never does: a read
// is retried, a write is not once it may have been applied. Each test counts
// the requests the stand-in for Dropbox received.

import { CredentialRefusedError } from 'module-kit/adapter_protocol';
import { WriteMayHaveAppliedError, WriteNotAppliedError } from 'module-kit/write_outcome';

import { DropboxClient } from '../api_client';

afterEach(() => jest.useRealTimers());

type Answer = () => Response | Error;

/** A fetch that answers each request in turn with the next answer, and counts them. */
function scripted(answers: Answer[]): { fetchImpl: typeof fetch; urls: string[] } {
  const urls: string[] = [];
  const fetchImpl = (async (input: Parameters<typeof fetch>[0]) => {
    urls.push(String(input));
    // Made fresh each time: a body is read once, and the kit lets the failed ones go.
    const next = answers[Math.min(urls.length, answers.length) - 1]();
    if (next instanceof Error) throw next;
    return next;
  }) as typeof fetch;
  return { fetchImpl, urls };
}

const listing = (): Response => new Response(JSON.stringify({ entries: [{ '.tag': 'folder', name: 'Deals', path_display: '/Deals' }] }));
const lostAnswer = (): Error => Object.assign(new TypeError('fetch failed'), { cause: Object.assign(new Error('read ECONNRESET'), { code: 'ECONNRESET' }) });

function clientOver(fetchImpl: typeof fetch): DropboxClient {
  return new DropboxClient('token', { baseUrl: 'http://dropbox.test', fetch: fetchImpl });
}

/** Runs the call to its end with the clock moved on, so the waits cost no time. */
async function settled<T>(call: Promise<T>): Promise<T | unknown> {
  const outcome = call.catch((error: unknown) => error);
  await jest.advanceTimersByTimeAsync(120_000);
  return outcome;
}

function messageOf(outcome: unknown): string {
  if (!(outcome instanceof Error)) throw new Error(`expected an error, got ${String(outcome)}`);
  return outcome.message;
}

describe('a read is sent again', () => {
  it('after a 429 that names a Retry-After', async () => {
    jest.useFakeTimers();
    const { fetchImpl, urls } = scripted([() => new Response('slow down', { status: 429, headers: { 'Retry-After': '2' } }), listing]);
    const outcome = await settled(clientOver(fetchImpl).listFolder(''));
    expect(outcome).toEqual([{ name: 'Deals', path: '/Deals', isFolder: true, size: null }]);
    expect(urls).toHaveLength(2);
  });

  it('after a 429 that names none', async () => {
    jest.useFakeTimers();
    const { fetchImpl, urls } = scripted([() => new Response('slow down', { status: 429 }), listing]);
    const outcome = await settled(clientOver(fetchImpl).listFolder(''));
    expect(outcome).toHaveLength(1);
    expect(urls).toHaveLength(2);
  });

  it('after a 500', async () => {
    jest.useFakeTimers();
    const { fetchImpl, urls } = scripted([() => new Response('oops', { status: 500 }), listing]);
    const outcome = await settled(clientOver(fetchImpl).listFolder(''));
    expect(outcome).toHaveLength(1);
    expect(urls).toHaveLength(2);
  });

  it('after a lost answer', async () => {
    jest.useFakeTimers();
    const { fetchImpl, urls } = scripted([lostAnswer, listing]);
    const outcome = await settled(clientOver(fetchImpl).listFolder(''));
    expect(outcome).toHaveLength(1);
    expect(urls).toHaveLength(2);
  });

  it('a download, which Dropbox takes as a POST, is a read too', async () => {
    jest.useFakeTimers();
    const { fetchImpl, urls } = scripted([() => new Response('oops', { status: 502 }), () => new Response('file bytes')]);
    const downloaded = await settled(clientOver(fetchImpl).download('/Deals/a.txt'));
    const body = typeof downloaded === 'object' && downloaded !== null ? Reflect.get(downloaded, 'body') : undefined;
    expect(body).toBeInstanceOf(ReadableStream);
    expect(await new Response(body instanceof ReadableStream ? body : null).text()).toBe('file bytes');
    expect(urls).toHaveLength(2);
  });

  it('gives up after four attempts, and the error still starts with the Dropbox prefix', async () => {
    jest.useFakeTimers();
    const { fetchImpl, urls } = scripted([() => new Response('down', { status: 500 })]);
    const outcome = await settled(clientOver(fetchImpl).listFolder(''));
    expect(messageOf(outcome)).toMatch(/^Dropbox rpc\(files\/list_folder\) failed — HTTP 500 after 4 attempts/);
    expect(urls).toHaveLength(4);
  });
});

describe('a write is never sent again once it may have been applied', () => {
  it('an upload whose answer is lost is sent once, and says it may have been applied', async () => {
    jest.useFakeTimers();
    const { fetchImpl, urls } = scripted([lostAnswer, () => new Response(JSON.stringify({ path_display: '/Deals/a.txt' }))]);
    const outcome = await settled(clientOver(fetchImpl).uploadBytes({ name: 'a.txt', parentPath: '/Deals', bytes: new TextEncoder().encode('hi') }));
    expect(urls).toHaveLength(1);
    expect(outcome).toBeInstanceOf(WriteMayHaveAppliedError);
    expect(messageOf(outcome)).toMatch(/^Dropbox upload failed — POST \/2\/files\/upload: network error/);
  });

  it('a create folder answered 500 is sent once, and says it may have been applied', async () => {
    jest.useFakeTimers();
    const { fetchImpl, urls } = scripted([() => new Response('oops', { status: 500 }), () => new Response(JSON.stringify({ metadata: { path_display: '/Deals/New' } }))]);
    const outcome = await settled(clientOver(fetchImpl).createFolder({ name: 'New', parentPath: '/Deals' }));
    expect(urls).toHaveLength(1);
    expect(outcome).toBeInstanceOf(WriteMayHaveAppliedError);
    expect(messageOf(outcome)).toMatch(/^Dropbox rpc\(files\/create_folder_v2\) failed — POST \/2\/files\/create_folder_v2: HTTP 500/);
  });

  describe.each([
    { name: 'a 200 whose body drops while it is read', answer: () => new Response(new ReadableStream({ start(controller) { controller.enqueue(new TextEncoder().encode('{"meta')); controller.error(new Error('socket hang up')); } })) },
    { name: 'a 200 whose body is not JSON', answer: () => new Response('<html>') },
    { name: 'a 200 whose body names no path', answer: () => new Response('{}') },
  ])('$name', ({ answer }) => {
    it('on a create folder is sent once, and says it may have been applied', async () => {
      jest.useFakeTimers();
      const { fetchImpl, urls } = scripted([answer]);
      const outcome = await settled(clientOver(fetchImpl).createFolder({ name: 'New', parentPath: '/Deals' }));
      expect(urls).toHaveLength(1);
      expect(outcome).toBeInstanceOf(WriteMayHaveAppliedError);
    });

    it('on an upload is sent once, and says it may have been applied', async () => {
      jest.useFakeTimers();
      const { fetchImpl, urls } = scripted([answer]);
      const outcome = await settled(clientOver(fetchImpl).uploadBytes({ name: 'a.txt', parentPath: '/Deals', bytes: new Uint8Array([1]) }));
      expect(urls).toHaveLength(1);
      expect(outcome).toBeInstanceOf(WriteMayHaveAppliedError);
    });
  });

  describe.each([
    { status: 501, kind: WriteMayHaveAppliedError },
    { status: 302, kind: WriteMayHaveAppliedError },
    { status: 409, kind: WriteNotAppliedError },
  ])('a write answered $status', ({ status, kind }) => {
    it('says what it did to the vendor', async () => {
      jest.useFakeTimers();
      const { fetchImpl, urls } = scripted([() => new Response('no', { status })]);
      const outcome = await settled(clientOver(fetchImpl).createFolder({ name: 'New', parentPath: '/Deals' }));
      expect(urls).toHaveLength(1);
      expect(outcome).toBeInstanceOf(kind);
    });
  });

  it('a read answered 501 stays a plain read failure', async () => {
    jest.useFakeTimers();
    const { fetchImpl } = scripted([() => new Response('no', { status: 501 })]);
    const outcome = await settled(clientOver(fetchImpl).listFolder(''));
    expect(outcome).not.toBeInstanceOf(WriteMayHaveAppliedError);
    expect(outcome).not.toBeInstanceOf(WriteNotAppliedError);
  });

  describe.each([
    { status: 500, kind: WriteMayHaveAppliedError },
    { status: 400, kind: WriteNotAppliedError },
  ])('a write answered $status whose body cannot be read', ({ status, kind }) => {
    const brokenBody = (): Response => new Response(new ReadableStream({ start(controller) { controller.error(new Error('socket hang up')); } }), { status });

    it('keeps the kind the status decided', async () => {
      jest.useFakeTimers();
      const { fetchImpl } = scripted([brokenBody]);
      const outcome = await settled(clientOver(fetchImpl).createFolder({ name: 'New', parentPath: '/Deals' }));
      expect(outcome).toBeInstanceOf(kind);
    });
  });

  it('a write refused with a 400 whose body cannot be read says so in its message', async () => {
    jest.useFakeTimers();
    const body = new ReadableStream({ start(controller) { controller.error(new Error('socket hang up')); } });
    const { fetchImpl } = scripted([() => new Response(body, { status: 400 })]);
    const outcome = await settled(clientOver(fetchImpl).createFolder({ name: 'New', parentPath: '/Deals' }));
    expect(messageOf(outcome)).toMatch(/could not be read/);
  });

  it('a create folder answered 408 is sent once, and says it may have been applied', async () => {
    jest.useFakeTimers();
    const { fetchImpl, urls } = scripted([() => new Response('timed out', { status: 408 }), () => new Response(JSON.stringify({ metadata: { path_display: '/Deals/New' } }))]);
    const outcome = await settled(clientOver(fetchImpl).createFolder({ name: 'New', parentPath: '/Deals' }));
    expect(urls).toHaveLength(1);
    expect(outcome).toBeInstanceOf(WriteMayHaveAppliedError);
    expect(messageOf(outcome)).toBe('Dropbox API error (files/create_folder_v2): 408 timed out');
  });

  it('an upload answered 408 is sent once, and says it may have been applied', async () => {
    jest.useFakeTimers();
    const { fetchImpl, urls } = scripted([() => new Response('timed out', { status: 408 }), () => new Response(JSON.stringify({ path_display: '/Deals/a.txt' }))]);
    const outcome = await settled(clientOver(fetchImpl).uploadBytes({ name: 'a.txt', parentPath: '/Deals', bytes: new TextEncoder().encode('hi') }));
    expect(urls).toHaveLength(1);
    expect(outcome).toBeInstanceOf(WriteMayHaveAppliedError);
  });

  it('a write the vendor refused with a 429 is sent again, because it did nothing', async () => {
    jest.useFakeTimers();
    const { fetchImpl, urls } = scripted([
      () => new Response('slow down', { status: 429, headers: { 'Retry-After': '1' } }),
      () => new Response(JSON.stringify({ metadata: { path_display: '/Deals/New' } })),
    ]);
    const outcome = await settled(clientOver(fetchImpl).createFolder({ name: 'New', parentPath: '/Deals' }));
    expect(outcome).toEqual({ path: '/Deals/New' });
    expect(urls).toHaveLength(2);
  });

  it('a write refused with a 4xx says it was not applied, in the words it always used', async () => {
    const { fetchImpl, urls } = scripted([() => new Response('{"error_summary":"path/conflict/folder"}', { status: 409 })]);
    const outcome = await clientOver(fetchImpl).createFolder({ name: 'New', parentPath: '/Deals' }).catch((error: unknown) => error);
    expect(urls).toHaveLength(1);
    expect(outcome).toBeInstanceOf(WriteNotAppliedError);
    expect(messageOf(outcome)).toBe('Dropbox API error (files/create_folder_v2): 409 {"error_summary":"path/conflict/folder"}');
  });

  it('an upload refused with a 400 says it was not applied, in the words it always used', async () => {
    const { fetchImpl } = scripted([() => new Response('bad arg', { status: 400 })]);
    const outcome = await clientOver(fetchImpl).uploadBytes({ name: 'a.txt', parentPath: '', bytes: new Uint8Array() }).catch((error: unknown) => error);
    expect(outcome).toBeInstanceOf(WriteNotAppliedError);
    expect(messageOf(outcome)).toBe('Dropbox upload failed: 400 bad arg');
  });
});

describe('a refused token', () => {
  it('on a read says so, names the credential, and is not sent again', async () => {
    const { fetchImpl, urls } = scripted([() => new Response('{"error_summary":"expired_access_token/"}', { status: 401 })]);
    const outcome = await clientOver(fetchImpl).listFolder('').catch((error: unknown) => error);
    expect(urls).toHaveLength(1);
    expect(outcome).toBeInstanceOf(CredentialRefusedError);
    expect(messageOf(outcome)).toMatch(/^Dropbox API error \(files\/list_folder\): 401 .*@lf\/dropbox/);
  });

  it('on a write says so, too', async () => {
    const { fetchImpl, urls } = scripted([() => new Response('{"error_summary":"invalid_access_token/"}', { status: 401 })]);
    const outcome = await clientOver(fetchImpl).uploadBytes({ name: 'a.txt', parentPath: '', bytes: new Uint8Array() }).catch((error: unknown) => error);
    expect(urls).toHaveLength(1);
    expect(outcome).toBeInstanceOf(CredentialRefusedError);
    expect(messageOf(outcome)).toMatch(/^Dropbox upload failed: 401 .*@lf\/dropbox/);
  });
});

describe('looking for a folder by name', () => {
  it('finds none when Dropbox says the parent is not there', async () => {
    const { fetchImpl } = scripted([() => new Response('{"error_summary":"path/not_found/."}', { status: 409 })]);
    expect(await clientOver(fetchImpl).findFolder({ name: 'New', parentPath: '/Gone' })).toBeNull();
  });

  it('fails, rather than finding none, when Dropbox kept failing', async () => {
    jest.useFakeTimers();
    const { fetchImpl } = scripted([() => new Response('down', { status: 500 })]);
    const outcome = await settled(clientOver(fetchImpl).findFolder({ name: 'New', parentPath: '/Deals' }));
    expect(messageOf(outcome)).toMatch(/^Dropbox rpc\(files\/list_folder\) failed — HTTP 500 after 4 attempts/);
  });
});

describe('the bytes a file carries', () => {
  it('an inline text file is sent as the text\'s own bytes', async () => {
    let sent: unknown;
    const fetchImpl = (async (_url: unknown, init?: RequestInit) => {
      sent = init?.body;
      return new Response(JSON.stringify({ path_display: '/a.txt' }));
    }) as typeof fetch;
    await clientOver(fetchImpl).createTextFile({ name: 'a.txt', content: 'héllo', parentPath: '' });
    expect(sent).toBeInstanceOf(Uint8Array);
    expect(Array.from(sent instanceof Uint8Array ? sent : [])).toEqual(Array.from(new TextEncoder().encode('héllo')));
  });
});
