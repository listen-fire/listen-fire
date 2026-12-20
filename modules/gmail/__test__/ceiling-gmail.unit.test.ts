// A walk of `Messages` is read a Gmail page at a time. At the module's own
// ceiling its last page says there were more; a ceiling and a page count are
// settings, and a setting that cannot be read fails the call by name.

import { makeMetaPosition } from 'movement-engine/public/catalog';

import type { GmailApiClient, GmailMessage } from '../api_client';
import { GmailAdapter } from '../adapter';
import { gmailEntryPoints, gmailRoot } from '../schema';
import { gmailSettingsFrom } from '../settings';
import { silentLog } from './host';

function wire(id: string): GmailMessage {
  return {
    id,
    threadId: `t-${id}`,
    labelIds: ['INBOX'],
    snippet: id,
    internalDate: String(Date.UTC(2026, 8, 22, 9, 30)),
    payload: { mimeType: 'text/plain', filename: '', headers: [{ name: 'Subject', value: `About ${id}` }], body: { size: 1, data: Buffer.from('hi').toString('base64url') } },
  };
}

/** A mailbox of `count` messages whose list answers at most `pageSize` at a time, with a token while more remain. */
function mailboxOf(count: number, pageSize: number) {
  const all = Array.from({ length: count }, (_, at) => wire(`k${at}`));
  const asked: number[] = [];
  const client = {
    credentials: { mailbox: 'nemo@example.com', method: 'oauth' },
    async listLabels() {
      return [{ id: 'INBOX', name: 'INBOX' }];
    },
    async listMessages(input: { maxResults?: number; pageToken?: string }) {
      const from = input.pageToken === undefined ? 0 : Number(input.pageToken);
      const size = Math.min(input.maxResults ?? 100, pageSize);
      asked.push(size);
      const next = from + size;
      return { messages: all.slice(from, next).map((m) => ({ id: m.id })), ...(next < count ? { nextPageToken: String(next) } : {}) };
    },
    async getMessage(id: string) {
      return all.find((m) => m.id === id)!;
    },
  } as unknown as GmailApiClient;
  return { client, asked };
}

function adapterWith(client: GmailApiClient, settings: Record<string, string> = {}): GmailAdapter {
  return new GmailAdapter({
    client: async () => client,
    readFile: async () => {
      throw new Error('this test hands the adapter no files to read');
    },
    log: silentLog,
    settings: gmailSettingsFrom(settings),
  });
}

const walk = (limit?: number) => ({
  position: makeMetaPosition('gmail'),
  fieldId: 'Messages',
  direction: 'outgoing' as const,
  ...(limit !== undefined ? { limit } : {}),
});

/** Every page of a walk, as the engine reads them: the cursor of one is the next's. */
async function pagesOf(adapter: GmailAdapter, limit?: number) {
  const pages = [];
  for (let cursor: unknown = undefined; ; ) {
    const page = await adapter.iterateRelatedPage(walk(limit), cursor);
    pages.push(page);
    if (page.nextCursor === undefined) return pages;
    cursor = page.nextCursor;
  }
}

describe('a walk of Messages past the module\'s ceiling', () => {
  it('says on its last page that there were more', async () => {
    const { client } = mailboxOf(150, 40);
    const pages = await pagesOf(adapterWith(client));
    expect(pages.map((page) => page.items.length)).toEqual([40, 40, 20]);
    expect(pages.map((page) => page.more)).toEqual([undefined, undefined, true]);
  });

  it('says nothing more of a mailbox that fits the ceiling exactly', async () => {
    const { client } = mailboxOf(100, 40);
    const pages = await pagesOf(adapterWith(client));
    expect(pages.reduce((sum, page) => sum + page.items.length, 0)).toBe(100);
    expect(pages.some((page) => page.more === true)).toBe(false);
  });

  it('says nothing of a LIMIT below the ceiling, which is what the program asked for', async () => {
    const { client } = mailboxOf(150, 40);
    const pages = await pagesOf(adapterWith(client), 20);
    expect(pages.map((page) => page.items.length)).toEqual([20]);
    expect(pages[0]?.more).toBeUndefined();
  });

  it('says nothing of a LIMIT equal to the ceiling, which is what the program asked for', async () => {
    const { client } = mailboxOf(150, 40);
    const pages = await pagesOf(adapterWith(client), 100);
    expect(pages.map((page) => page.items.length)).toEqual([40, 40, 20]);
    expect(pages.some((page) => page.more === true)).toBe(false);
  });

  it('says more when its own ceiling, not the LIMIT, ended a walk whose LIMIT it could not take', async () => {
    const { client } = mailboxOf(150, 40);
    const unsent = { ...walk(20), orderBy: { fieldId: 'Subject', direction: 'asc' as const } };
    const pages = [];
    for (let cursor: unknown = undefined; ; ) {
      const page = await adapterWith(client).iterateRelatedPage(unsent, cursor);
      pages.push(page);
      if (page.nextCursor === undefined) break;
      cursor = page.nextCursor;
    }
    expect(pages.reduce((sum, page) => sum + page.items.length, 0)).toBe(100);
    expect(pages.at(-1)?.more).toBe(true);
  });

  it('reads all 150 with search_ceiling 200', async () => {
    const { client } = mailboxOf(150, 40);
    const pages = await pagesOf(adapterWith(client, { search_ceiling: '200' }));
    expect(pages.reduce((sum, page) => sum + page.items.length, 0)).toBe(150);
    expect(pages.some((page) => page.more === true)).toBe(false);
  });

  it('keeps the old whole answer for a caller that does not page', async () => {
    const { client } = mailboxOf(150, 40);
    expect(await adapterWith(client).getRelated(walk())).toHaveLength(100);
  });

  it('keeps the page limit as a setting', async () => {
    const { client } = mailboxOf(150, 10);
    await expect(pagesOf(adapterWith(client, { search_pages: '3' }))).rejects.toThrow(
      'Gmail answered this walk in pages too small to finish it: after 3 pages it had found 30 of the 100 messages asked for, and still had a token for more. Narrow the search.',
    );
  });

  it('refuses a LIMIT above the setting, naming it', async () => {
    const { client } = mailboxOf(150, 40);
    await expect(adapterWith(client, { search_ceiling: '50' }).iterateRelatedPage(walk(60))).rejects.toThrow(
      'Gmail returns at most 50 messages in one walk, and this walk asks for 60. Ask for 50 or fewer, or narrow the search.',
    );
  });

  it('refuses by name a cursor whose count is negative, not whole or not finite', async () => {
    const { client } = mailboxOf(150, 40);
    const refusal = 'GmailAdapter: the cursor of a walk of Messages is not one this module gave.';
    for (const count of [-1, 1.5, Number.NaN, Number.POSITIVE_INFINITY]) {
      for (const cursor of [{ found: count, pages: 0 }, { found: 0, pages: count }]) {
        await expect(adapterWith(client).iterateRelatedPage(walk(), cursor)).rejects.toThrow(refusal);
      }
    }
  });

  it('declares the ceiling on its edge, as the entry point and as the mailbox\'s own edge', async () => {
    const entry = gmailEntryPoints(200).find((point) => point.collectionName === 'Messages');
    expect(entry?.capability?.ceiling).toBe(200);
    const edge = gmailRoot(200).references.find((reference) => reference.name === 'Messages');
    expect(edge?.capability?.ceiling).toBe(200);
    const described = await adapterWith(mailboxOf(1, 1).client, { search_ceiling: '200' }).listEntryPoints();
    expect(described.find((point) => point.collectionName === 'Messages')?.capability?.ceiling).toBe(200);
  });
});

describe('Gmail settings', () => {
  it('a setting that cannot be read fails the call by name', () => {
    expect(() => gmailSettingsFrom({ search_ceiling: 'lots' })).toThrow('Gmail setting search_ceiling: a whole number from 1 to 500 (default 100), got "lots"');
    for (const bad of ['0', '501', '-1', '1.5', '', ' 100', '1e2']) {
      expect(() => gmailSettingsFrom({ search_ceiling: bad })).toThrow(`Gmail setting search_ceiling: a whole number from 1 to 500 (default 100), got ${JSON.stringify(bad)}`);
    }
    expect(() => gmailSettingsFrom({ search_pages: '0' })).toThrow('Gmail setting search_pages: a whole number of at least 1 (default 20), got "0"');
    expect(() => gmailSettingsFrom({ search_pages: 'many' })).toThrow('Gmail setting search_pages: a whole number of at least 1 (default 20), got "many"');
  });

  it('reads the defaults when nothing is set and the numbers when they are', () => {
    expect(gmailSettingsFrom({})).toEqual({ searchCeiling: 100, searchPages: 20, resyncPages: 100, narrowPages: 5, pollBatch: 100, resyncHours: 24, pendingGraceSeconds: 900, resyncOverlapSeconds: 900, maxAttachmentBytes: 26214400, maxAttachedBytes: 18874368, bodyTextCharacters: 16777216 });
    expect(gmailSettingsFrom({ search_ceiling: '500', search_pages: '1' })).toEqual({ searchCeiling: 500, searchPages: 1, resyncPages: 100, narrowPages: 5, pollBatch: 100, resyncHours: 24, pendingGraceSeconds: 900, resyncOverlapSeconds: 900, maxAttachmentBytes: 26214400, maxAttachedBytes: 18874368, bodyTextCharacters: 16777216 });
  });
});
