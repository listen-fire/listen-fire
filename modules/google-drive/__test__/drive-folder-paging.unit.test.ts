// A folder's children are read to the end: each page's `nextPageToken` is
// followed, up to a bound on pages. Past the bound, or when Google gives a
// page token twice, the read fails by name; it never answers a short list.
// Every test gives the client a fixed number of answers, so a read that does
// not stop where it should fails at once ("no answer left") instead of hanging.

import { GoogleDriveClient } from '../drive/drive_client';
import { driveSettingsFrom } from '../settings';

interface Sent {
  url: URL;
}

function scripted(answers: unknown[]): { sent: Sent[]; fetch: typeof fetch } {
  const sent: Sent[] = [];
  return {
    sent,
    fetch: async (input, init) => {
      const request = new Request(input as RequestInfo, init);
      sent.push({ url: new URL(request.url) });
      const next = answers.shift();
      if (next === undefined) throw new Error('no answer left: the read asked for more pages than the script holds');
      return new Response(JSON.stringify(next), { status: 200, headers: { 'content-type': 'application/json' } });
    },
  };
}

const page = (names: string[], next?: string) => ({
  files: names.map((name) => ({ id: `id-${name}`, name, mimeType: 'text/plain' })),
  ...(next === undefined ? {} : { nextPageToken: next }),
});

const client = (fetch: typeof globalThis.fetch, folderPages?: number) =>
  new GoogleDriveClient({ accessToken: async () => 't', fetch, baseUrl: 'https://drive.test', ...(folderPages !== undefined ? { folderPages } : {}) });

describe('a folder with more children than one page', () => {
  it('is read to the end, each request carrying the token of the page before', async () => {
    const { sent, fetch } = scripted([page(['a', 'b'], 'T1'), page(['c', 'd'], 'T2'), page(['e'])]);
    const items = await client(fetch).listChildren({ parentId: 'f', kind: 'file' });
    expect(items.map((i) => i.name)).toEqual(['a', 'b', 'c', 'd', 'e']);
    expect(sent.map((s) => s.url.searchParams.get('pageToken'))).toEqual([null, 'T1', 'T2']);
    expect(sent[0].url.searchParams.get('fields')).toBe('nextPageToken,files(id,name,mimeType,webViewLink,size)');
  });

  it('fails by name past the bound on pages, and does not ask for another', async () => {
    const { sent, fetch } = scripted([page(['a'], 'T1'), page(['b'], 'T2'), page(['c'], 'T3'), page(['d'])]);
    await expect(client(fetch, 3).listChildren({ parentId: 'fold-x', kind: 'file' })).rejects.toThrow(
      /Google Drive: the folder fold-x has more than 3 pages of children \(200 each\), so its list was not read.*folder_pages/s,
    );
    expect(sent).toHaveLength(3);
  });

  it('fails by name when Google gives a page token it already gave', async () => {
    const { sent, fetch } = scripted([page(['a'], 'T1'), page(['b'], 'T1'), page(['c'])]);
    await expect(client(fetch).listChildren({ parentId: 'fold-x' })).rejects.toThrow(
      /Google Drive: the folder fold-x: Google gave the page token "T1" twice, so its list was not read/,
    );
    expect(sent).toHaveLength(2);
  });

  it('a folder of one page makes one request', async () => {
    const { sent, fetch } = scripted([page(['a'])]);
    expect((await client(fetch, 1).listChildren({ parentId: 'f' })).map((i) => i.name)).toEqual(['a']);
    expect(sent).toHaveLength(1);
  });
});

describe('the setting folder_pages', () => {
  it('is 50 by default', () => {
    expect(driveSettingsFrom({}).folderPages).toBe(50);
  });
  it('is read from the install', () => {
    expect(driveSettingsFrom({ folder_pages: '7' }).folderPages).toBe(7);
  });
  it.each(['0', '-1', '1.5', 'lots', ''])('%j fails naming the setting, never replaced by the default', (raw) => {
    expect(() => driveSettingsFrom({ folder_pages: raw })).toThrow(/Google Drive setting folder_pages: a whole number of at least 1 \(default 50\)/);
  });
});

describe('the setting folder_page_size', () => {
  const asked = async (size?: number) => {
    const { sent, fetch } = scripted([page(['a'])]);
    const sized = new GoogleDriveClient({ accessToken: async () => 't', fetch, baseUrl: 'https://drive.test', ...(size !== undefined ? { folderPageSize: size } : {}) });
    await sized.listChildren({ parentId: 'f' });
    return sent[0].url.searchParams.get('pageSize');
  };

  it('is 200 by default, and the request asks for 200', async () => {
    expect(driveSettingsFrom({}).folderPageSize).toBe(200);
    expect(await asked()).toBe('200');
  });
  it('is read from the install, and the request asks for it', async () => {
    expect(driveSettingsFrom({ folder_page_size: '1000' }).folderPageSize).toBe(1000);
    expect(await asked(1000)).toBe('1000');
  });
  it('is the size the failure past folder_pages names', async () => {
    const { fetch } = scripted([page(['a'], 'T1'), page(['b'], 'T2')]);
    const sized = new GoogleDriveClient({ accessToken: async () => 't', fetch, baseUrl: 'https://drive.test', folderPages: 1, folderPageSize: 50 });
    await expect(sized.listChildren({ parentId: 'f' })).rejects.toThrow('has more than 1 pages of children (50 each)');
  });
  it.each(['0', '1001', '1.5', 'lots', ''])('%j fails naming the setting, never replaced by the default', (raw) => {
    expect(() => driveSettingsFrom({ folder_page_size: raw })).toThrow(/Google Drive setting folder_page_size: a whole number from 1 to 1000 \(default 200\)/);
  });
});


describe('the setting upload_sends', () => {
  it('is 20 by default, and takes a whole number of at least 1', () => {
    expect(driveSettingsFrom({}).uploadSends).toBe(20);
    expect(driveSettingsFrom({ upload_sends: '50' }).uploadSends).toBe(50);
    expect(() => driveSettingsFrom({ upload_sends: '0' })).toThrow(/Google Drive setting upload_sends: a whole number of at least 1 \(default 20\)/);
  });
});
