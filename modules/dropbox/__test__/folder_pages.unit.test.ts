// A folder Dropbox lists in pages is read to its end, or the read fails naming
// the folder, the pages read and the setting that raises the limit. Each test
// counts the requests the stand-in for Dropbox received, and the stand-in
// answers a bounded number of them, so a read that does not end fails at once.

import { DropboxClient } from '../api_client';
import { DEFAULT_DROPBOX_SETTINGS, dropboxSettingsFrom } from '../settings';

interface Seen {
  url: string;
  body: Record<string, unknown>;
}

const entry = (n: number) => ({ '.tag': 'file', name: `f${n}.txt`, path_display: `/Deals/f${n}.txt`, size: n });

/** A Dropbox that lists `count` entries, `perPage` at a time, through `list_folder` and `list_folder/continue`. */
function folderOf(count: number, options: { perPage?: number; sameCursor?: boolean; bound?: number } = {}) {
  const perPage = options.perPage ?? 2000;
  const bound = options.bound ?? 60;
  const seen: Seen[] = [];
  let served = 0;
  const fetchImpl = (async (input: Parameters<typeof fetch>[0], init?: RequestInit) => {
    const body: Record<string, unknown> = JSON.parse(String(init?.body ?? '{}'));
    seen.push({ url: String(input), body });
    if (seen.length > bound) throw new Error(`the fake Dropbox answers no more than ${bound} requests`);
    const continued = String(input).endsWith('/list_folder/continue');
    const at = !continued ? 0 : options.sameCursor === true ? served : Number(String(body.cursor).replace('cursor-', ''));
    const to = Math.min(count, at + perPage);
    served = to;
    const cursor = options.sameCursor === true ? 'cursor-stuck' : `cursor-${to}`;
    return new Response(JSON.stringify({ entries: Array.from({ length: to - at }, (_, i) => entry(at + i)), cursor, has_more: to < count }));
  }) as typeof fetch;
  return { fetchImpl, seen };
}

const clientOver = (fetchImpl: typeof fetch, folderPages?: number) =>
  new DropboxClient('token', { baseUrl: 'http://dropbox.test', fetch: fetchImpl, ...(folderPages !== undefined ? { folderPages } : {}) });

describe('a folder listing', () => {
  it('follows has_more and the cursor to the end, with list_folder/continue', async () => {
    const { fetchImpl, seen } = folderOf(5000, { perPage: 2000 });
    const entries = await clientOver(fetchImpl).listFolder('/Deals');
    expect(entries).toHaveLength(5000);
    expect(new Set(entries.map((e) => e.path)).size).toBe(5000);
    expect(seen.map((s) => s.url)).toEqual([
      'http://dropbox.test/2/files/list_folder',
      'http://dropbox.test/2/files/list_folder/continue',
      'http://dropbox.test/2/files/list_folder/continue',
    ]);
    expect(seen[1]?.body).toEqual({ cursor: 'cursor-2000' });
  });

  it('asks for 2000 entries a page, Dropbox\'s most', async () => {
    const { fetchImpl, seen } = folderOf(10);
    await clientOver(fetchImpl).listFolder('/Deals');
    expect(seen[0]?.body).toMatchObject({ path: '/Deals', limit: 2000 });
  });

  it('fails past folder_pages naming the folder, the pages, the entries and the setting', async () => {
    const { fetchImpl, seen } = folderOf(5000, { perPage: 1000 });
    await expect(clientOver(fetchImpl, 2).listFolder('/Deals')).rejects.toThrow(
      /^@lf\/dropbox: reading the folder "\/Deals" stopped after 2 pages \(2000 entries\) with more still to read\. Raise the setting folder_pages \(now 2\) to read more\.$/,
    );
    expect(seen).toHaveLength(2);
  });

  it('reads a folder of exactly the pages allowed', async () => {
    const { fetchImpl } = folderOf(2000, { perPage: 1000 });
    expect(await clientOver(fetchImpl, 2).listFolder('/Deals')).toHaveLength(2000);
  });

  it('fails when Dropbox gives the same cursor twice, after two requests', async () => {
    const { fetchImpl, seen } = folderOf(5000, { perPage: 1000, sameCursor: true });
    await expect(clientOver(fetchImpl).listFolder('/Deals')).rejects.toThrow(/reading the folder "\/Deals" was given the same cursor twice, after 2 pages and 2000 entries/);
    expect(seen.length).toBeLessThan(5);
  });

  it('names the root as the account\'s root', async () => {
    const { fetchImpl } = folderOf(5000, { perPage: 1000 });
    await expect(clientOver(fetchImpl, 1).listFolder('')).rejects.toThrow(/reading the account's root folder stopped after 1 pages/);
  });

  it('is the read a folder search makes too: a folder past the pages fails the write, it is not "no such folder"', async () => {
    const { fetchImpl } = folderOf(5000, { perPage: 1000 });
    await expect(clientOver(fetchImpl, 1).findFolder({ name: 'Archive', parentPath: '/Deals' })).rejects.toThrow(/folder_pages/);
  });
});

describe('the Dropbox settings', () => {
  it('default folder_pages to 50', () => {
    expect(dropboxSettingsFrom({})).toEqual(DEFAULT_DROPBOX_SETTINGS);
    expect(DEFAULT_DROPBOX_SETTINGS.folderPages).toBe(50);
  });

  it.each(['0', 'many', '1.5', '-2', '', '1e3', '0x10', ' 7'])('refuse folder_pages %j naming it', (raw) => {
    expect(() => dropboxSettingsFrom({ folder_pages: raw })).toThrow(/@lf\/dropbox: the setting folder_pages must be a whole number, at least 1/);
  });
});
