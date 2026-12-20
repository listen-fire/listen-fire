// Gmail's poll of `Messages` and `Labelings` — what the taken filter reads,
// reading history to the end, and the cursor's resume point when a poll stops
// short. No network: the API client is faked, per label and per page.


import type { GmailApiClient } from '../api_client';

import {
  GmailApiError,
  type GmailHistoryAddition,
  type GmailLabelAddition,
  type GmailMessage,
  type GmailMessageRef,
  type GmailProfile,
} from '../api_client';
import { GmailPollSource } from '../poll';
import { gmailSettingsFrom } from '../settings';


function wireMessage(id: string, labelIds: string[] = ['INBOX']): GmailMessage {
  return {
    id,
    threadId: `thread-${id}`,
    labelIds,
    snippet: '',
    internalDate: String(Date.UTC(2026, 8, 22, 9, 0)),
    payload: {
      mimeType: 'text/plain',
      filename: '',
      headers: [
        { name: 'Subject', value: `About ${id}` },
        { name: 'From', value: 'founder@startup.example' },
      ],
      body: { size: 4, data: Buffer.from('Hi.', 'utf8').toString('base64url') },
    },
  };
}

interface HistoryPage {
  added: GmailHistoryAddition[];
  labelled?: GmailLabelAddition[];
  historyId?: string;
}

interface Calls {
  history: { startHistoryId: string; labelId?: string; pageToken?: string; types?: readonly string[] }[];
  list: { query?: string; maxResults?: number; includeSpamTrash?: boolean; pageToken?: string }[];
  get: string[];
  labels: number;
}

/** A fake whose history is PAGED per label: page n's token is `"<label>:<n>"`. */
function fakeClient(setup: {
  messages: GmailMessage[];
  history?: Record<string, HistoryPage[]>;
  historyExpired?: boolean;
  /** What every `messages.list` returns, whatever the query. */
  search?: GmailMessageRef[];
  /** A PAGED search instead: page n's token is `"search:<n>"`. */
  searchPages?: GmailMessageRef[][];
  /** The search answers a page with the token it was asked with. */
  repeatToken?: boolean;
  /** What a search by one Message-ID answers, by the id given after `rfc822msgid:`. */
  byMessageId?: Record<string, GmailMessageRef[]>;
  /** The nth (from 1) `messages.list` fails. */
  failListAt?: number;
  /** A broken loop fails in seconds: past this many `messages.list` requests the fake throws. */
  mostLists?: number;
  /** Answers every `messages.list` itself, given the request and how many were asked before it. */
  answer?: (input: { query?: string; pageToken?: string; maxResults?: number }, asked: number) => { messages: GmailMessageRef[]; nextPageToken?: string };
}) {
  const calls: Calls = { history: [], list: [], get: [], labels: 0 };
  const byId = new Map(setup.messages.map((m) => [m.id, m]));
  const client = {
    credentials: { mailbox: 'nemo@example.com', method: 'oauth' },
    async listLabels() {
      calls.labels += 1;
      return [
        { id: 'INBOX', name: 'INBOX' },
        { id: 'Label_deals', name: 'Deals' },
        { id: 'Label_other', name: 'Other' },
      ];
    },
    async getProfile(): Promise<GmailProfile> {
      return { emailAddress: 'nemo@example.com', historyId: '9000' };
    },
    async listHistory(input: { startHistoryId: string; labelId?: string; pageToken?: string; types?: readonly string[] }) {
      calls.history.push(input);
      if (setup.historyExpired) {
        throw new GmailApiError('history_expired', 404, 'history.list', 'Not Found');
      }
      const pages = setup.history?.[input.labelId ?? '*'] ?? [{ added: [], historyId: '5000' }];
      const index = input.pageToken === undefined ? 0 : Number(input.pageToken.split(':')[1]);
      const page = pages[index];
      const next = index + 1 < pages.length ? `${input.labelId}:${index + 1}` : undefined;
      return {
        added: page.added,
        labelled: page.labelled ?? [],
        ...(next !== undefined ? { nextPageToken: next } : {}),
        ...(page.historyId !== undefined ? { historyId: page.historyId } : {}),
      };
    },
    async listMessages(input: {
      query?: string;
      maxResults?: number;
      includeSpamTrash?: boolean;
      pageToken?: string;
    }) {
      calls.list.push(input);
      if (calls.list.length > (setup.mostLists ?? 50)) throw new Error('the fake answers no more messages.list requests');
      if (calls.list.length === setup.failListAt) throw new GmailApiError('other', 500, 'users.messages.list', 'boom');
      if (setup.answer !== undefined) return setup.answer(input, calls.list.length - 1);
      const byMessageId = /rfc822msgid:(\S+)/.exec(input.query ?? '')?.[1];
      if (byMessageId !== undefined) {
        const all = setup.byMessageId?.[byMessageId] ?? [];
        const from = input.pageToken === undefined ? 0 : Number(input.pageToken.split(':')[1]);
        const to = from + (input.maxResults ?? 100);
        return { messages: all.slice(from, to), ...(to < all.length ? { nextPageToken: `msgid:${to}` } : {}) };
      }
      if (setup.searchPages === undefined) return { messages: setup.search ?? [] };
      const index = input.pageToken === undefined ? 0 : Number(input.pageToken.split(':')[1]);
      const next = index + 1 < setup.searchPages.length ? `search:${setup.repeatToken ? 1 : index + 1}` : undefined;
      return {
        messages: setup.searchPages[index],
        ...(next !== undefined ? { nextPageToken: next } : {}),
      };
    },
    async getMessage(id: string): Promise<GmailMessage> {
      calls.get.push(id);
      const message = byId.get(id);
      if (!message) throw new GmailApiError('other', 404, 'users.messages.get', 'gone');
      return message;
    },
  };
  return { client, calls };
}

/** The fake implements exactly the methods the poll calls. */
function asClient(client: unknown): GmailApiClient {
  return client as GmailApiClient;
}

function pollWith(setup: Parameters<typeof fakeClient>[0]) {
  const { client, calls } = fakeClient(setup);
  return { source: new GmailPollSource(async () => asClient(client)), calls };
}

const added = (id: string, historyId: string): GmailHistoryAddition => ({
  id,
  threadId: `thread-${id}`,
  historyId,
});

const MARK = { historyId: '4000', lastSeenAt: '2026-09-21T00:00:00.000Z' };

// A listen's taken filter, as the host hands it over.
const lit = (value: unknown) => ({ type: 'static', value });
const cmp = (field: string, op: string, value: unknown) => ({
  type: 'compare',
  op,
  left: { type: 'property', propertyTypeId: field, fieldOnly: true },
  right: Array.isArray(value) ? { type: 'list', elements: value.map(lit) } : lit(value),
});
const and = (...operands: unknown[]) => ({ type: 'logical', op: 'and', operands });
const or = (...operands: unknown[]) => ({ type: 'logical', op: 'or', operands });
const INBOX = cmp('Labels', 'contains', 'INBOX');

type Answer = Awaited<ReturnType<GmailPollSource['poll']>>;
const landed = (answer: Answer) => answer.arrivals.flatMap((a) => ('landing' in a ? [a] : []));
const ids = (answer: Answer) => landed(answer).map((a) => a.identity);

describe('a listen on Messages', () => {
  it('reads the history of the label it holds and delivers each message, the filter applied', async () => {
    const { source, calls } = pollWith({
      messages: [wireMessage('m1')],
      history: { INBOX: [{ added: [added('m1', '4001')], historyId: '5000' }] },
    });
    const answer = await source.poll({ edge: 'Messages', filter: INBOX, cursor: MARK });

    expect(calls.history).toEqual([{ startHistoryId: '4000', labelId: 'INBOX', types: ['messageAdded'] }]);
    expect(answer.arrivals).toEqual([
      expect.objectContaining({
        edge: 'Messages',
        identity: 'm1',
        occurredAt: '2026-09-22T09:00:00.000Z',
        takenApplied: true,
        landing: expect.objectContaining({ recordId: 'm1', recordType: 'Message', fields: expect.objectContaining({ Subject: 'About m1', subject: 'About m1', Labels: ['INBOX'] }) }),
      }),
    ]);
    expect(answer.cursor).toMatchObject({ historyId: '5000' });
  });

  it('with no labels, reads the whole mailbox and searches Spam and Trash too', async () => {
    const { source, calls } = pollWith({
      messages: [wireMessage('sent', ['SENT'])],
      history: { '*': [{ added: [added('sent', '4001')], historyId: '5000' }] },
      search: [{ id: 'sent' }],
    });
    const answer = await source.poll({ edge: 'Messages', filter: cmp('Query', 'eq', 'to:rita'), cursor: MARK });

    expect(calls.history[0]).not.toHaveProperty('labelId');
    expect(calls.list[0]).toEqual({ query: 'to:rita', maxResults: 100, includeSpamTrash: true });
    expect(ids(answer)).toEqual(['sent']);
    expect(landed(answer)[0]?.landing.fields).toMatchObject({ Query: 'to:rita' });
  });

  it('holds every label List.includes names: a user label by its name, a message lacking one is not delivered', async () => {
    const { source, calls } = pollWith({
      messages: [wireMessage('both', ['INBOX', 'Label_deals']), wireMessage('inbox', ['INBOX'])],
      history: { INBOX: [{ added: [added('both', '4001'), added('inbox', '4002')], historyId: '5000' }] },
      search: [{ id: 'both' }, { id: 'inbox' }],
    });
    const answer = await source.poll({ edge: 'Messages', filter: and(INBOX, cmp('Labels', 'contains', 'Deals'), cmp('Query', 'eq', 'from:acme')), cursor: MARK });

    expect(calls.labels).toBe(1);
    expect(calls.list[0]?.query).toBe('label:INBOX label:Deals from:acme');
    expect(ids(answer)).toEqual(['both']);
  });

  it('hears mail carrying any label of an OR of List.includes, each user label by its name', async () => {
    const { source, calls } = pollWith({
      messages: [wireMessage('deals', ['INBOX', 'Label_deals']), wireMessage('other', ['Label_other']), wireMessage('plain', ['INBOX'])],
      history: { '*': [{ added: [added('deals', '4001'), added('other', '4002'), added('plain', '4003')], historyId: '5000' }] },
      search: [{ id: 'deals' }, { id: 'other' }, { id: 'plain' }],
    });
    const either = or(cmp('Labels', 'contains', 'Deals'), cmp('Labels', 'contains', 'Other'));
    const answer = await source.poll({ edge: 'Messages', filter: and(either, cmp('Query', 'eq', 'from:acme')), cursor: MARK });

    expect(calls.history[0]).not.toHaveProperty('labelId');
    expect(calls.list[0]).toEqual({ query: '{label:Deals label:Other} from:acme', maxResults: 100 });
    expect(ids(answer)).toEqual(['deals', 'other']);
    expect(answer.arrivals.every((a) => 'takenApplied' in a && a.takenApplied === true)).toBe(true);
  });

  it('delivers Labels by name, a user label as the mailbox calls it and a system label as Gmail does', async () => {
    const { source, calls } = pollWith({
      messages: [wireMessage('deals', ['INBOX', 'Label_deals'])],
      history: { INBOX: [{ added: [added('deals', '4001')], historyId: '5000' }] },
      search: [{ id: 'deals' }],
    });
    const answer = await source.poll({ edge: 'Messages', filter: and(INBOX, cmp('Labels', 'contains', 'Deals')), cursor: MARK });

    expect(answer.arrivals.map((a) => 'landing' in a && a.landing.fields['Labels'])).toEqual([['INBOX', 'Deals']]);
    expect(calls.labels).toBe(1);
  });

  it('a listen on an address field polls as an unfiltered listen does, and fires only on the messages that match', async () => {
    const withTo = (id: string, to: string) => {
      const base = wireMessage(id);
      return { ...base, payload: { ...base.payload!, headers: [...base.payload!.headers!, { name: 'To', value: to }] } };
    };
    const setup = () => ({
      messages: [withTo('hers', 'bob@x.com, "Rita" <Rita@acme.com>'), withTo('his', 'bob@x.com')],
      history: { INBOX: [{ added: [added('hers', '4001'), added('his', '4002')], historyId: '5000' }] },
    });
    const plain = pollWith(setup());
    await plain.source.poll({ edge: 'Messages', filter: INBOX, cursor: MARK });

    const toRita = pollWith(setup());
    const answer = await toRita.source.poll({ edge: 'Messages', filter: and(INBOX, cmp('To Addresses', 'contains', 'rita@acme.com')), cursor: MARK });
    expect(toRita.calls).toEqual(plain.calls);
    expect(toRita.calls.list).toEqual([]);
    expect(ids(answer)).toEqual(['hers']);
    expect(answer.cursor).toEqual(expect.not.objectContaining({ pending: expect.anything() }));

    const fromOther = pollWith(setup());
    const heard = await fromOther.source.poll({ edge: 'Messages', filter: and(INBOX, cmp('From Address', 'eq', 'someone@else.example')), cursor: MARK });
    expect(fromOther.calls).toEqual(plain.calls);
    expect(ids(heard)).toEqual([]);
  });

  it('applies the rest of the filter over the message it fetched', async () => {
    const { source } = pollWith({
      messages: [wireMessage('invoice'), wireMessage('hello')],
      history: { INBOX: [{ added: [added('invoice', '4001'), added('hello', '4002')], historyId: '5000' }] },
    });
    const answer = await source.poll({ edge: 'Messages', filter: and(INBOX, cmp('Subject', 'contains', 'invoice')), cursor: MARK });
    expect(ids(answer)).toEqual(['invoice']);
  });

  it('leaves the whole of a filter it cannot read to the host', async () => {
    const { source } = pollWith({
      messages: [wireMessage('m1')],
      history: { '*': [{ added: [added('m1', '4001')], historyId: '5000' }] },
    });
    const answer = await source.poll({ edge: 'Messages', filter: or(INBOX, cmp('Subject', 'contains', 'SPAM')), cursor: MARK });
    expect(ids(answer)).toEqual(['m1']);
    expect(answer.arrivals[0]).not.toHaveProperty('takenApplied');
  });

  it('sets the mark on its first poll and delivers nothing', async () => {
    const { source, calls } = pollWith({ messages: [] });
    const answer = await source.poll({ edge: 'Messages', filter: INBOX });
    expect(answer.arrivals).toEqual([]);
    expect(answer.cursor).toMatchObject({ historyId: '9000' });
    expect(calls.history).toEqual([]);
  });

  it('refuses an edge it does not have, by name', async () => {
    const { source } = pollWith({ messages: [] });
    await expect(source.poll({ edge: 'Threads', cursor: MARK })).rejects.toThrow('@lf/gmail: no edge Threads to poll (its listenable edges are Messages and Labelings)');
  });
});

describe('reading history to the end', () => {
  it('follows every page of a label', async () => {
    const { source, calls } = pollWith({
      messages: [wireMessage('p1'), wireMessage('p2'), wireMessage('p3')],
      history: {
        INBOX: [
          { added: [added('p1', '4001')] },
          { added: [added('p2', '4002')] },
          { added: [added('p3', '4003')], historyId: '5000' },
        ],
      },
    });
    const answer = await source.poll({ edge: 'Messages', filter: INBOX, cursor: MARK });

    expect(calls.history.map((c) => c.pageToken)).toEqual([undefined, 'INBOX:1', 'INBOX:2']);
    expect(ids(answer).sort()).toEqual(['p1', 'p2', 'p3']);
    expect(answer.cursor).toMatchObject({ historyId: '5000' });
  });

  it('stops at a poll’s worth and marks just before the first arrival it left', async () => {
    const first = Array.from({ length: 100 }, (_, i) => added(`a${i}`, String(4001 + i)));
    const second = Array.from({ length: 5 }, (_, i) => added(`b${i}`, String(4101 + i)));
    const { source, calls } = pollWith({
      messages: [...first, ...second].map((ref) => wireMessage(ref.id)),
      history: { INBOX: [{ added: first }, { added: second }, { added: [], historyId: '5000' }] },
    });
    const answer = await source.poll({ edge: 'Messages', filter: INBOX, cursor: MARK });

    // One page was a poll's worth — the next page stays in Gmail's history.
    expect(calls.history).toHaveLength(1);
    expect(answer.arrivals).toHaveLength(100);
    expect(answer.cursor).toMatchObject({ historyId: '4100' });
  });

  it('keeps the last seen time when it stopped short, so a resync after Gmail drops the marker still reaches what it left (G2)', async () => {
    const first = Array.from({ length: 100 }, (_, i) => added(`a${i}`, String(4001 + i)));
    const left = Array.from({ length: 200 }, (_, i) => added(`b${i}`, String(4101 + i)));
    const { source } = pollWith({
      messages: [...first, ...left].map((ref) => wireMessage(ref.id)),
      history: { INBOX: [{ added: first }, { added: left }, { added: [], historyId: '5000' }] },
    });
    const stopped = await source.poll({ edge: 'Messages', filter: INBOX, cursor: MARK });
    expect(stopped.arrivals).toHaveLength(100);
    expect(stopped.cursor).toMatchObject({ historyId: '4100', lastSeenAt: MARK.lastSeenAt });

    // Gmail then drops the marker: the resync searches from the time kept, which the 200 left behind were received after.
    const expired = pollWith({ messages: left.map((ref) => wireMessage(ref.id)), historyExpired: true, search: left.map(({ id }) => ({ id })) });
    const resynced = await expired.source.poll({ edge: 'Messages', filter: INBOX, cursor: stopped.cursor });
    const after = Number(/after:(\d+)/.exec(expired.calls.list[0]?.query ?? '')?.[1]);
    expect(after).toBeLessThanOrEqual(Date.parse(MARK.lastSeenAt) / 1000);
    expect(ids(resynced)).toHaveLength(200);
  });

  it('caps the union across the labels a labeling listen names and resumes from the first change not taken', async () => {
    const labelled = (prefix: string, label: string, start: number) =>
      Array.from({ length: 60 }, (_, i) => ({ id: `${prefix}${i}`, threadId: 't', historyId: String(start + 2 * i), label }));
    const deals = labelled('d', 'Label_deals', 4001);
    const other = labelled('o', 'Label_other', 4002);
    const { source } = pollWith({
      messages: [...deals, ...other].map((ref) => wireMessage(ref.id)),
      history: {
        Label_deals: [{ added: [], labelled: deals, historyId: '5000' }],
        Label_other: [{ added: [], labelled: other, historyId: '5000' }],
      },
    });
    const answer = await source.poll({ edge: 'Labelings', filter: cmp('Label', 'in', ['Deals', 'Other']), cursor: MARK });

    // Interleaved by history id, 4001…4100 are the hundred taken.
    expect(answer.arrivals).toHaveLength(100);
    expect(answer.cursor).toMatchObject({ historyId: '4100' });
  });
});

describe('an expired change marker', () => {
  it('resyncs messages by a search from the last look, over the labels held', async () => {
    const { source, calls } = pollWith({
      messages: [wireMessage('pitch', ['INBOX'])],
      historyExpired: true,
      search: [{ id: 'pitch', threadId: 't' }],
    });
    const answer = await source.poll({ edge: 'Messages', filter: and(INBOX, cmp('Query', 'eq', '-from:project-a.vc')), cursor: MARK });

    const since = Date.parse(MARK.lastSeenAt) / 1000 - 900;
    expect(calls.list[0]).toEqual({ query: `label:INBOX after:${since} -from:project-a.vc`, maxResults: 100 });
    expect(ids(answer)).toEqual(['pitch']);
    expect(answer.cursor).toMatchObject({ historyId: '9000' });
  });

  const resyncPages = (counts: number[]) => counts.map((count, page) => Array.from({ length: count }, (_, n) => ({ id: `p${page}m${n}`, threadId: 't' })));
  const resyncMessages = (pages: { id: string }[][]) => pages.flat().map((ref) => wireMessage(ref.id));

  it('reads every page of the resync, delivers each message once, and moves the mark', async () => {
    const pages = resyncPages([100, 100, 40]);
    const { source, calls } = pollWith({ messages: resyncMessages(pages), historyExpired: true, searchPages: pages, mostLists: 7 });
    const answer = await source.poll({ edge: 'Messages', filter: INBOX, cursor: MARK });

    const delivered = ids(answer);
    expect(delivered).toHaveLength(240);
    expect(new Set(delivered).size).toBe(240);
    // Read twice: the second pass holds every id of the first.
    expect(calls.list.map((call) => call.pageToken)).toEqual([undefined, 'search:1', 'search:2', undefined, 'search:1', 'search:2']);
    expect(calls.get).toHaveLength(240);
    expect(answer.cursor).toMatchObject({ historyId: '9000' });
  });

  it('fails the poll when a page of the resync fails, so no checkpoint is returned', async () => {
    const pages = resyncPages([100, 100, 40]);
    const { source } = pollWith({ messages: resyncMessages(pages), historyExpired: true, searchPages: pages, failListAt: 2, mostLists: 5 });
    await expect(source.poll({ edge: 'Messages', filter: INBOX, cursor: MARK })).rejects.toThrow(/messages.list failed/);
  });

  it('fails by name past resync_pages, saying how far it got and the setting that raises it', async () => {
    const pages = resyncPages([100, 100, 40]);
    const { client } = fakeClient({ messages: resyncMessages(pages), historyExpired: true, searchPages: pages, mostLists: 5 });
    const twoPages = new GmailPollSource(async () => asClient(client), { settings: gmailSettingsFrom({ resync_pages: '2' }) });
    await expect(twoPages.poll({ edge: 'Messages', filter: INBOX, cursor: MARK })).rejects.toThrow(
      /reading the messages since 2026-09-20T23:45:00.000Z after Gmail dropped its change marker stopped after 2 pages \(200 messages\) with more still to read. Raise the setting resync_pages \(now 2\)/,
    );
  });

  it('fails by name when Gmail gives the same page token twice', async () => {
    const pages = resyncPages([10, 10, 10]);
    const { source } = pollWith({ messages: resyncMessages(pages), historyExpired: true, searchPages: pages, repeatToken: true, mostLists: 6 });
    await expect(source.poll({ edge: 'Messages', filter: INBOX, cursor: MARK })).rejects.toThrow(/was given the same page token twice, after 2 pages and 20 messages/);
  });

  describe('a message removed while the resync pages, where page tokens are offsets (G3)', () => {
    /** A search whose page token is an offset into the list as it stands when asked. `remove` runs after each answer. */
    const offsetSearch = (list: string[], remove: (asked: number, list: string[]) => void) => (input: { pageToken?: string }, asked: number) => {
      const from = input.pageToken === undefined ? 0 : Number(input.pageToken.split(':')[1]);
      const page = list.slice(from, from + 100).map((id) => ({ id }));
      const next = from + 100 < list.length ? `off:${from + 100}` : undefined;
      remove(asked, list);
      return { messages: page, ...(next !== undefined ? { nextPageToken: next } : {}) };
    };
    const mailbox = () => Array.from({ length: 150 }, (_, n) => `m${n}`);

    it('reads the listing again until a pass holds every id of the one before, and delivers what the first pass skipped', async () => {
      const list = mailbox();
      // After page one is answered, m5 (on page one) is deleted: page two starts one later and m100 falls between the pages.
      const { source, calls } = pollWith({
        messages: list.filter((id) => id !== 'm5').map((id) => wireMessage(id)),
        historyExpired: true,
        answer: offsetSearch(list, (asked, l) => (asked === 0 ? l.splice(5, 1) : undefined)),
        mostLists: 8,
      });
      const answer = await source.poll({ edge: 'Messages', filter: INBOX, cursor: MARK });
      const delivered = ids(answer);
      expect(delivered).toContain('m100');
      expect(new Set(delivered).size).toBe(149);
      // Pass one (2 pages) lost m5 by pass two (2 pages); pass three agrees with pass two.
      expect(calls.list).toHaveLength(6);
      expect(answer.cursor).toMatchObject({ historyId: '9000' });
    });

    it('fails by name, with no checkpoint, when the passes never agree within resync_pages pages', async () => {
      const list = mailbox();
      const { client } = fakeClient({
        messages: list.map((id) => wireMessage(id)),
        historyExpired: true,
        answer: offsetSearch(list, (asked, l) => (asked % 2 === 0 ? l.splice(0, 1) : undefined)),
        mostLists: 20,
      });
      const six = new GmailPollSource(async () => asClient(client), { settings: gmailSettingsFrom({ resync_pages: '6' }) });
      await expect(six.poll({ edge: 'Messages', filter: INBOX, cursor: MARK })).rejects.toThrow(
        /reading the messages since .* after Gmail dropped its change marker read 6 pages before two readings agreed: 3 whole readings, each missing a message the one before it listed, and the next could not be finished\. .*Raise the setting resync_pages \(now 6\) to read more; while messages keep being removed during the reading .* more pages do not help\. The poll's checkpoint did not move/,
      );
    });
  });

  describe('a message the search had not indexed when the resync read the marker (G1)', () => {
    const T0 = Date.UTC(2026, 8, 28, 12, 0);
    let clock = T0;
    beforeEach(() => {
      clock = T0;
      jest.spyOn(Date, 'now').mockImplementation(() => clock);
    });
    afterEach(() => jest.restoreAllMocks());

    // Gmail's index shows `late` only from the second search on; it arrived before the resync read the marker, so history from that marker never shows it.
    const indexing = () => {
      let searches = 0;
      return (input: { query?: string }) => {
        searches += 1;
        const early = [{ id: 'early' }];
        return { messages: /after:/.test(input.query ?? '') && searches > 1 ? [{ id: 'late' }, ...early] : early };
      };
    };

    // Received a minute before the resync: inside the stretch searched again.
    const justBefore = (id: string): GmailMessage => ({ ...wireMessage(id), internalDate: String(T0 - 60 * 1000) });

    it('searches the stretch around the resync again on the next poll, and delivers what the index shows by then', async () => {
      const answer = indexing();
      const resync = pollWith({ messages: [justBefore('early'), justBefore('late')], historyExpired: true, answer });
      const first = await resync.source.poll({ edge: 'Messages', filter: INBOX, cursor: MARK });
      expect(ids(first)).toEqual(['early']);
      // The search starts the overlap (900 seconds) before the last look.
      expect(resync.calls.list[0]?.query).toBe(`label:INBOX after:${Date.parse(MARK.lastSeenAt) / 1000 - 900}`);
      const at = T0 / 1000;
      expect(first.cursor).toEqual({ historyId: '9000', lastSeenAt: new Date(T0).toISOString(), recheck: { after: at - 900, before: at + 900, seen: ['early'] } });
      expect(first.pollAgainAt).toBe(new Date((at + 900) * 1000).toISOString());

      clock = T0 + 60 * 1000;
      const next = pollWith({ messages: [justBefore('early'), justBefore('late')], history: { INBOX: [{ added: [], historyId: '9100' }] }, answer });
      const second = await next.source.poll({ edge: 'Messages', filter: INBOX, cursor: first.cursor });
      expect(next.calls.list[0]?.query).toBe(`label:INBOX after:${at - 900} before:${at + 900}`);
      expect(ids(second)).toEqual(['late']);
      // `early` was seen: listed again, never fetched again.
      expect(next.calls.get).toEqual(['late']);
      expect(second.cursor).toMatchObject({ historyId: '9100', recheck: { after: at - 900, before: at + 900, seen: ['late', 'early'] } });
    });

    it('makes its last search in a poll that starts at the end of the stretch, then stops searching', async () => {
      const at = T0 / 1000;
      const cursor = { historyId: '9000', lastSeenAt: new Date(T0).toISOString(), recheck: { after: at - 900, before: at + 900, seen: ['early'] } };
      clock = T0 + 900 * 1000;
      const last = pollWith({ messages: [wireMessage('late')], history: { INBOX: [{ added: [], historyId: '9100' }] }, search: [{ id: 'late' }, { id: 'early' }] });
      const answer = await last.source.poll({ edge: 'Messages', filter: INBOX, cursor });
      expect(ids(answer)).toEqual(['late']);
      expect(answer.cursor).not.toHaveProperty('recheck');
      expect(answer).not.toHaveProperty('pollAgainAt');

      const after = pollWith({ messages: [], history: { INBOX: [{ added: [], historyId: '9200' }] } });
      await after.source.poll({ edge: 'Messages', filter: INBOX, cursor: answer.cursor });
      expect(after.calls.list).toEqual([]);
    });

    describe('the stretch searched again, in more cases (I7)', () => {
      const at = T0 / 1000;
      const open = { historyId: '9000', lastSeenAt: new Date(T0).toISOString(), recheck: { after: at - 900, before: at + 900, seen: ['early'] } };
      const quiet = { INBOX: [{ added: [], historyId: '9100' }] };

      it('joins a second resync while the first stretch is still open, and searches both on the next poll', async () => {
        clock = T0 + 60 * 1000;
        const again = pollWith({ messages: [justBefore('early')], historyExpired: true, search: [{ id: 'early' }] });
        const answer = await again.source.poll({ edge: 'Messages', filter: INBOX, cursor: open });
        const later = (T0 + 60 * 1000) / 1000;
        expect(answer.cursor).toMatchObject({ recheck: { after: at - 900, before: later + 900, seen: ['early'] } });

        clock = T0 + 120 * 1000;
        const next = pollWith({ messages: [justBefore('late')], history: quiet, search: [{ id: 'late' }, { id: 'early' }] });
        const searched = await next.source.poll({ edge: 'Messages', filter: INBOX, cursor: answer.cursor });
        expect(next.calls.list[0]?.query).toBe(`label:INBOX after:${at - 900} before:${later + 900}`);
        expect(ids(searched)).toEqual(['late']);
      });

      it('searches the stretch once, and closes it, on the first poll after an outage longer than the stretch', async () => {
        clock = T0 + 6 * 60 * 60 * 1000;
        const { source, calls } = pollWith({ messages: [justBefore('late')], history: quiet, search: [{ id: 'late' }, { id: 'early' }] });
        const answer = await source.poll({ edge: 'Messages', filter: INBOX, cursor: open });
        expect(calls.list).toHaveLength(1);
        expect(ids(answer)).toEqual(['late']);
        expect(answer.cursor).not.toHaveProperty('recheck');
        expect(answer).not.toHaveProperty('pollAgainAt');
      });

      it('reads a stretch longer than one page until two readings agree, and delivers every message of it', async () => {
        clock = T0 + 60 * 1000;
        const pages = [Array.from({ length: 100 }, (_, n) => ({ id: `s${n}` })), [{ id: 's100' }, { id: 'early' }]];
        const { source, calls } = pollWith({ messages: pages.flat().map((ref) => justBefore(ref.id)), history: quiet, searchPages: pages });
        const answer = await source.poll({ edge: 'Messages', filter: INBOX, cursor: open });
        expect(calls.list.map((call) => call.pageToken)).toEqual([undefined, 'search:1', undefined, 'search:1']);
        expect(new Set(ids(answer)).size).toBe(101);
        expect(ids(answer)).not.toContain('early');
      });

      it('reads a checkpoint with no second search field as one with none open: no search, none written', async () => {
        clock = T0 + 60 * 1000;
        const { source, calls } = pollWith({ messages: [], history: quiet });
        const answer = await source.poll({ edge: 'Messages', filter: INBOX, cursor: { historyId: '9000', lastSeenAt: new Date(T0).toISOString() } });
        expect(calls.list).toEqual([]);
        expect(answer.cursor).toEqual({ historyId: '9100', lastSeenAt: new Date(clock).toISOString() });
      });

      it('keeps at most 1,000 ids as seen; one past that is fetched again by the next search, never lost', async () => {
        clock = T0 + 60 * 1000;
        const pages = Array.from({ length: 12 }, (_, page) => Array.from({ length: 100 }, (_, n) => ({ id: `s${page * 100 + n}` })));
        const messages = pages.flat().map((ref) => justBefore(ref.id));
        const first = pollWith({ messages, history: quiet, searchPages: pages });
        const answer = await first.source.poll({ edge: 'Messages', filter: INBOX, cursor: open });
        expect(new Set(ids(answer)).size).toBe(1200);
        const seen = (answer.cursor as { recheck: { seen: string[] } }).recheck.seen;
        expect(seen).toHaveLength(1000);

        clock = T0 + 120 * 1000;
        const next = pollWith({ messages, history: { INBOX: [{ added: [], historyId: '9200' }] }, searchPages: pages });
        const again = await next.source.poll({ edge: 'Messages', filter: INBOX, cursor: answer.cursor });
        expect(next.calls.get).toHaveLength(200);
        expect(ids(again)).toEqual(expect.arrayContaining(['s1199']));
      });
    });

    describe('when the second search of the stretch fails (I1)', () => {
      const at = T0 / 1000;
      const open = { historyId: '9000', lastSeenAt: new Date(T0).toISOString(), recheck: { after: at - 900, before: at + 900, seen: ['early'] } };
      const arriving = { INBOX: [{ added: [added('fresh', '9001')], historyId: '9100' }] };
      const memoryKv = () => {
        const held = new Map<string, unknown>();
        return {
          held,
          kv: {
            get: async (key: string) => held.get(key),
            set: async (key: string, value: unknown) => void held.set(key, value),
            delete: async (key: string) => void held.delete(key),
            list: async () => [],
            compareAndSet: async () => false,
          },
        };
      };
      const sourceOf = (setup: Parameters<typeof fakeClient>[0], kv = memoryKv().kv, settings = gmailSettingsFrom({})) => {
        const { client, calls } = fakeClient(setup);
        const log = { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() };
        return { source: new GmailPollSource(async () => asClient(client), { log, kv, settings }), calls, log };
      };

      it('still delivers what history names and stores its place, keeps the stretch as it was, and logs the failure by name', async () => {
        clock = T0 + 60 * 1000;
        const { source, calls, log } = sourceOf({ messages: [wireMessage('fresh')], history: arriving, failListAt: 1 });
        const answer = await source.poll({ edge: 'Messages', filter: INBOX, cursor: open });
        expect(ids(answer)).toEqual(['fresh']);
        expect(answer.cursor).toEqual({ ...open, historyId: '9100', lastSeenAt: new Date(clock).toISOString() });
        expect(answer.pollAgainAt).toBe(new Date((at + 900) * 1000).toISOString());
        expect(calls.list).toHaveLength(1);
        expect(log.warn).toHaveBeenCalledWith(
          "[gmail] the search of the messages from 2026-09-28T11:45:00.000Z to 2026-09-28T12:15:00.000Z again failed; the messages Gmail's history names are delivered, and the next poll searches the stretch again. Gmail users.messages.list failed (other 500): boom",
        );
      });

      it('delivers what history names while a stretch too long for resync_pages fails every search, naming the setting', async () => {
        clock = T0 + 60 * 1000;
        const pages = [[{ id: 'a' }], [{ id: 'b' }], [{ id: 'c' }]];
        const { source, log } = sourceOf({ messages: [wireMessage('fresh')], history: arriving, searchPages: pages }, memoryKv().kv, gmailSettingsFrom({ resync_pages: '2' }));
        const answer = await source.poll({ edge: 'Messages', filter: INBOX, cursor: open });
        expect(ids(answer)).toEqual(['fresh']);
        expect(answer.cursor).toMatchObject({ historyId: '9100', recheck: open.recheck });
        expect(log.warn).toHaveBeenCalledWith(expect.stringContaining('stopped after 2 pages (2 messages) with more still to read. Raise the setting resync_pages (now 2) to read more.'));
      });

      it('fails one poll by name when the last search at the stretch\'s end fails, and the next poll goes on without the stretch', async () => {
        clock = T0 + 900 * 1000;
        const { kv, held } = memoryKv();
        const failing = sourceOf({ messages: [wireMessage('fresh')], history: arriving, failListAt: 1 }, kv);
        await expect(failing.source.poll({ edge: 'Messages', filter: INBOX, cursor: open })).rejects.toThrow(
          "@lf/gmail: the messages from 2026-09-28T11:45:00.000Z to 2026-09-28T12:15:00.000Z, around the moment Gmail dropped its change marker, were never read a second time: the last search of them failed. A message in them that Gmail's search did not show yet when the marker was dropped may have been missed. Raise the setting resync_pages (now 100) if the search needs more pages. The next poll goes on without this stretch. Gmail users.messages.list failed (other 500): boom",
        );
        expect(held.size).toBe(1);

        // The host hands the same cursor again.
        clock = T0 + 960 * 1000;
        const next = sourceOf({ messages: [wireMessage('fresh')], history: arriving, failListAt: 1 }, kv);
        const answer = await next.source.poll({ edge: 'Messages', filter: INBOX, cursor: open });
        expect(ids(answer)).toEqual(['fresh']);
        expect(next.calls.list).toEqual([]);
        expect(answer.cursor).not.toHaveProperty('recheck');
        expect(answer).not.toHaveProperty('pollAgainAt');
        expect(held.size).toBe(0);
        expect(next.log.warn).toHaveBeenCalledWith(
          '[gmail] the messages from 2026-09-28T11:45:00.000Z to 2026-09-28T12:15:00.000Z were never read a second time (the poll before this one failed saying so); the listen goes on without them',
        );
      });
    });

    it('takes the overlap from the setting resync_overlap_seconds, and refuses one under 300 or over a day', async () => {
      const { client, calls } = fakeClient({ messages: [], historyExpired: true });
      const hour = new GmailPollSource(async () => asClient(client), { settings: gmailSettingsFrom({ resync_overlap_seconds: '3600' }) });
      const answer = await hour.poll({ edge: 'Messages', filter: INBOX, cursor: MARK });
      expect(calls.list[0]?.query).toBe(`label:INBOX after:${Date.parse(MARK.lastSeenAt) / 1000 - 3600}`);
      expect(answer.cursor).toMatchObject({ recheck: { after: T0 / 1000 - 3600, before: T0 / 1000 + 3600 } });
      expect(() => gmailSettingsFrom({ resync_overlap_seconds: '299' })).toThrow('Gmail setting resync_overlap_seconds: a whole number from 300 to 86400 (default 900), got "299"');
      expect(() => gmailSettingsFrom({ resync_overlap_seconds: '86401' })).toThrow('from 300 to 86400');
    });
  });

  it('fails the resync with no checkpoint, and the poll from the checkpoint the host kept delivers every message', async () => {
    const pages = resyncPages([100, 100, 40]);
    const failing = pollWith({ messages: resyncMessages(pages), historyExpired: true, searchPages: pages, failListAt: 2, mostLists: 8 });
    const failed = await failing.source.poll({ edge: 'Messages', filter: INBOX, cursor: MARK }).then(
      () => undefined,
      (error: unknown) => error,
    );
    expect(String(failed)).toMatch(/messages.list failed/);
    // The host keeps the cursor it had: the next poll is handed MARK again.
    const again = pollWith({ messages: resyncMessages(pages), historyExpired: true, searchPages: pages, mostLists: 8 });
    const answer = await again.source.poll({ edge: 'Messages', filter: INBOX, cursor: MARK });
    expect(new Set(ids(answer)).size).toBe(240);
    expect(again.calls.list[0]?.query).toBe(failing.calls.list[0]?.query);
  });

  describe('a message Gmail answers "not found" for when it is fetched (I2)', () => {
    const T0 = Date.UTC(2026, 8, 28, 12, 0);
    let clock = T0;
    beforeEach(() => {
      clock = T0;
      jest.spyOn(Date, 'now').mockImplementation(() => clock);
    });
    afterEach(() => jest.restoreAllMocks());
    const logged = () => ({ debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() });
    const sourceOf = (messages: GmailMessage[], history: Record<string, HistoryPage[]> = {}) => {
      const { client, calls } = fakeClient({ messages, history });
      const log = logged();
      return { source: new GmailPollSource(async () => asClient(client), { log }), calls, log };
    };
    const firstSeenAt = new Date(T0).toISOString();

    it('keeps it pending, never fails the poll on it, and delivers it when a later fetch finds it', async () => {
      const first = sourceOf([wireMessage('kept')], { INBOX: [{ added: [added('passing', '4001'), added('kept', '4002')], historyId: '5000' }] });
      const answer = await first.source.poll({ edge: 'Messages', filter: INBOX, cursor: MARK });
      expect(ids(answer)).toEqual(['kept']);
      expect(answer.cursor).toMatchObject({ historyId: '5000', pending: [{ id: 'passing', firstSeenAt }] });
      expect(first.log.warn).not.toHaveBeenCalled();

      clock = T0 + 60 * 1000;
      const later = sourceOf([wireMessage('passing')]);
      const delivered = await later.source.poll({ edge: 'Messages', filter: INBOX, cursor: answer.cursor });
      expect(ids(delivered)).toEqual(['passing']);
      expect(delivered.cursor).not.toHaveProperty('pending');
    });

    it('is dropped only once the grace has ended, with a line in the host\'s log', async () => {
      clock = T0 + 900 * 1000;
      const { source, calls, log } = sourceOf([]);
      const answer = await source.poll({ edge: 'Messages', filter: INBOX, cursor: { ...MARK, pending: [{ id: 'gone', firstSeenAt }] } });
      expect(calls.get).toEqual(['gone']);
      expect(answer.arrivals).toEqual([]);
      expect(answer.cursor).not.toHaveProperty('pending');
      expect(log.warn).toHaveBeenCalledWith(
        '[gmail] message gone: Gmail has answered "not found" for it since 2026-09-28T12:00:00.000Z (900 seconds, pending_grace_seconds 900), so it is taken as deleted and is not delivered',
      );
    });
  });

  it('never replays label additions: the resync skips them and marks from now', async () => {
    const { source, calls } = pollWith({ messages: [wireMessage('m1')], historyExpired: true });
    const answer = await source.poll({ edge: 'Labelings', filter: cmp('Label', 'eq', 'Deals'), cursor: MARK });
    expect(answer.arrivals).toEqual([]);
    expect(calls.list).toEqual([]);
    expect(answer.cursor).toMatchObject({ historyId: '9000' });
  });
});

describe('an arrival the search has not caught up on', () => {
  const T0 = Date.UTC(2026, 8, 28, 12, 0);
  let clock = T0;
  beforeEach(() => {
    clock = T0;
    jest.spyOn(Date, 'now').mockImplementation(() => clock);
  });
  afterEach(() => jest.restoreAllMocks());

  const QUERY = and(INBOX, cmp('Query', 'eq', '-from:project-a.vc'));

  it('is carried as pending with the time it was first seen, not dropped', async () => {
    const { source, calls } = pollWith({
      messages: [wireMessage('pitch')],
      history: { INBOX: [{ added: [added('pitch', '4001')], historyId: '5000' }] },
      search: [],
    });
    const answer = await source.poll({ edge: 'Messages', filter: QUERY, cursor: MARK });

    expect(answer.arrivals).toEqual([]);
    expect(calls.get).toEqual([]);
    expect(answer.cursor).toMatchObject({ historyId: '5000', pending: [{ id: 'pitch', firstSeenAt: new Date(T0).toISOString() }] });
  });

  it('is delivered on a later poll once the search admits it', async () => {
    const pending = [{ id: 'pitch', firstSeenAt: new Date(T0).toISOString() }];
    clock = T0 + 2 * 60 * 1000;
    const { source, calls } = pollWith({ messages: [wireMessage('pitch')], search: [{ id: 'pitch', threadId: 't' }] });
    const answer = await source.poll({ edge: 'Messages', filter: QUERY, cursor: { ...MARK, pending } });

    expect(ids(answer)).toEqual(['pitch']);
    expect(calls.get).toEqual(['pitch']);
    expect(answer.cursor).not.toHaveProperty('pending');
  });

  it('keeps its first-seen time while it waits', async () => {
    const firstSeenAt = new Date(T0).toISOString();
    clock = T0 + 5 * 60 * 1000;
    const { source } = pollWith({ messages: [], search: [] });
    const answer = await source.poll({ edge: 'Messages', filter: QUERY, cursor: { ...MARK, pending: [{ id: 'pitch', firstSeenAt }] } });
    expect(answer.cursor).toMatchObject({ pending: [{ id: 'pitch', firstSeenAt }] });
  });

  it('is decided once the grace window has passed: a message deleted meanwhile is not delivered, and the host\'s log says so', async () => {
    clock = T0 + 15 * 60 * 1000;
    const log = { debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() };
    const { client, calls } = fakeClient({ messages: [], search: [] });
    const source = new GmailPollSource(async () => asClient(client), { log });
    const answer = await source.poll({ edge: 'Messages', filter: QUERY, cursor: { ...MARK, pending: [{ id: 'internal', firstSeenAt: new Date(T0).toISOString() }] } });
    expect(calls.list).toHaveLength(1);
    expect(answer.arrivals).toEqual([]);
    expect(answer.cursor).not.toHaveProperty('pending');
    expect(log.info).toHaveBeenCalledWith("[gmail] message internal was deleted before the listen's query could be decided for it; it is not delivered");
  });

  it('reads further search pages for an id the first page did not hold', async () => {
    const { source, calls } = pollWith({
      messages: [wireMessage('m1')],
      history: { INBOX: [{ added: [added('m1', '4001')], historyId: '5000' }] },
      searchPages: [[{ id: 'newer', threadId: 't' }], [{ id: 'm1', threadId: 't' }], [{ id: 'x' }]],
    });
    const answer = await source.poll({ edge: 'Messages', filter: and(INBOX, cmp('Query', 'eq', 'from:acme.com')), cursor: MARK });

    expect(calls.list.map((c) => c.pageToken)).toEqual([undefined, 'search:1']);
    expect(ids(answer)).toEqual(['m1']);
  });

  describe('when the search has more pages than narrow_pages reads', () => {
    const withMessageId = (id: string, messageId: string | null): GmailMessage => {
      const message = wireMessage(id);
      const headers = [...(message.payload?.headers ?? []), ...(messageId === null ? [] : [{ name: 'Message-Id', value: `<${messageId}>` }])];
      return { ...message, payload: { ...message.payload, headers } };
    };
    const busy = [[{ id: 'a' }], [{ id: 'b' }], [{ id: 'c' }], [{ id: 'd' }]];
    const twoPages = gmailSettingsFrom({ narrow_pages: '2' });
    const arrival = { INBOX: [{ added: [added('old', '4001')], historyId: '5000' }] };
    const sourceFor = (setup: Parameters<typeof fakeClient>[0], settings = twoPages) => {
      const { client, calls } = fakeClient(setup);
      return { source: new GmailPollSource(async () => asClient(client), { settings }), calls };
    };

    it('asks the search about the id by its own Message-ID, and delivers it when the search admits it', async () => {
      const { source, calls } = sourceFor({ messages: [withMessageId('old', 'old@x')], history: arrival, searchPages: busy, byMessageId: { 'old@x': [{ id: 'old' }] }, mostLists: 4 });
      const answer = await source.poll({ edge: 'Messages', filter: QUERY, cursor: MARK });

      expect(ids(answer)).toEqual(['old']);
      expect(calls.list.map((call) => call.query)).toEqual([
        'label:INBOX -from:project-a.vc',
        'label:INBOX -from:project-a.vc',
        'label:INBOX -from:project-a.vc rfc822msgid:old@x',
      ]);
      expect(answer.cursor).not.toHaveProperty('pending');
    });

    it('fails the poll, with no checkpoint, when the lookup by Message-ID fails', async () => {
      const { source } = sourceFor({ messages: [withMessageId('old', 'old@x')], history: arrival, searchPages: busy, failListAt: 3, mostLists: 4 });
      await expect(source.poll({ edge: 'Messages', filter: QUERY, cursor: MARK })).rejects.toThrow(/messages.list failed/);
    });

    it('looks for the id among every message sharing its Message-ID, not only the first Gmail answers (G4)', async () => {
      const { source, calls } = sourceFor({
        messages: [withMessageId('old', 'old@x')],
        history: arrival,
        searchPages: busy,
        byMessageId: { 'old@x': [{ id: 'sent-copy' }, { id: 'old' }] },
        mostLists: 4,
      });
      const answer = await source.poll({ edge: 'Messages', filter: QUERY, cursor: MARK });
      expect(ids(answer)).toEqual(['old']);
      expect(calls.list[2]).toMatchObject({ query: 'label:INBOX -from:project-a.vc rfc822msgid:old@x', maxResults: 100 });
    });

    /** The listen's search is `busy`; a search by one message's own terms answers `index` without the query, `query` with it. */
    const asked = (own: { index: string[]; query: string[] }) => (input: { query?: string; pageToken?: string }) => {
      const query = input.query ?? '';
      if (/rfc822msgid:|before:/.test(query)) return { messages: (query.includes('-from:') ? own.query : own.index).map((id) => ({ id })) };
      const page = input.pageToken === undefined ? 0 : Number(input.pageToken.split(':')[1]);
      return { messages: busy[page] ?? [], ...(page + 1 < busy.length ? { nextPageToken: `search:${page + 1}` } : {}) };
    };
    const logged = () => ({ debug: jest.fn(), info: jest.fn(), warn: jest.fn(), error: jest.fn() });
    const decidingSource = (setup: Parameters<typeof fakeClient>[0], log = logged()) => {
      const { client, calls } = fakeClient(setup);
      return { source: new GmailPollSource(async () => asClient(client), { settings: twoPages, log }), calls, log };
    };
    const graceOver = () => {
      clock = T0 + 15 * 60 * 1000;
    };
    const waiting = { ...MARK, pending: [{ id: 'old', firstSeenAt: new Date(T0).toISOString() }] };

    it('keeps the id pending when the search by Message-ID excludes it, and at the end of the grace drops it only once Gmail\'s search shows the message, saying so', async () => {
      const setup = { messages: [withMessageId('old', 'old@x')], history: arrival, answer: asked({ index: ['old'], query: [] }), mostLists: 6 };
      const first = await decidingSource(setup).source.poll({ edge: 'Messages', filter: QUERY, cursor: MARK });
      expect(first.arrivals).toEqual([]);
      expect(first.cursor).toMatchObject({ pending: [{ id: 'old' }] });

      graceOver();
      const later = decidingSource({ ...setup, history: {} });
      const answer = await later.source.poll({ edge: 'Messages', filter: QUERY, cursor: waiting });
      expect(answer.arrivals).toEqual([]);
      expect(answer.cursor).not.toHaveProperty('pending');
      // The index is asked first, without the query; then the query decides.
      expect(later.calls.list.slice(-2).map((call) => call.query)).toEqual(['rfc822msgid:old@x', 'label:INBOX -from:project-a.vc rfc822msgid:old@x']);
      expect(later.log.info).toHaveBeenCalledWith("[gmail] message old: Gmail's search shows it and the listen's query excludes it; it is not delivered");
    });

    it('delivers, with a warning, a message Gmail\'s search still does not show at the end of the grace (G6)', async () => {
      graceOver();
      const { source, log } = decidingSource({ messages: [withMessageId('old', 'old@x')], answer: asked({ index: [], query: [] }), mostLists: 6 });
      const answer = await source.poll({ edge: 'Messages', filter: QUERY, cursor: waiting });
      expect(ids(answer)).toEqual(['old']);
      expect(answer.cursor).not.toHaveProperty('pending');
      expect(log.warn).toHaveBeenCalledWith(
        "[gmail] message old: Gmail's search still does not show it 900 seconds after it arrived (pending_grace_seconds 900), so whether the listen's query admits it cannot be told; it is delivered, and a run may start for a message the query would exclude",
      );
    });

    it('asks about a message with no Message-ID by its own time, and never fails the poll for it (G5)', async () => {
      const received = Date.UTC(2026, 8, 22, 9, 0) / 1000;
      const setup = { messages: [withMessageId('old', null)], history: arrival, answer: asked({ index: ['old'], query: [] }), mostLists: 6 };
      const first = decidingSource(setup);
      const answer = await first.source.poll({ edge: 'Messages', filter: QUERY, cursor: MARK });
      expect(answer.arrivals).toEqual([]);
      expect(answer.cursor).toMatchObject({ historyId: '5000', pending: [{ id: 'old' }] });
      expect(first.calls.list[2]?.query).toBe(`label:INBOX -from:project-a.vc after:${received - 1} before:${received + 2}`);

      // Admitted by its own time: delivered.
      const admitted = decidingSource({ ...setup, answer: asked({ index: ['old'], query: ['old'] }) });
      expect(ids(await admitted.source.poll({ edge: 'Messages', filter: QUERY, cursor: MARK }))).toEqual(['old']);

      // At the end of the grace the same window decides it.
      graceOver();
      const later = decidingSource({ ...setup, history: {} });
      const decided = await later.source.poll({ edge: 'Messages', filter: QUERY, cursor: waiting });
      expect(decided.arrivals).toEqual([]);
      expect(decided.cursor).not.toHaveProperty('pending');
      expect(later.log.info).toHaveBeenCalledWith("[gmail] message old: Gmail's search shows it and the listen's query excludes it; it is not delivered");
    });

    it('delivers, with a warning, a message with neither a Message-ID nor a time to ask by, once its grace is over (G5)', async () => {
      const bare = { ...withMessageId('old', null), internalDate: null };
      const first = await decidingSource({ messages: [bare], history: arrival, answer: asked({ index: [], query: [] }), mostLists: 6 }).source.poll({ edge: 'Messages', filter: QUERY, cursor: MARK });
      expect(first.cursor).toMatchObject({ pending: [{ id: 'old' }] });

      graceOver();
      const { source, log } = decidingSource({ messages: [bare], answer: asked({ index: [], query: [] }), mostLists: 6 });
      expect(ids(await source.poll({ edge: 'Messages', filter: QUERY, cursor: waiting }))).toEqual(['old']);
      expect(log.warn).toHaveBeenCalledWith(expect.stringContaining('[gmail] message old has neither a Message-ID nor a time Gmail\'s search can be asked about'));
    });
  });

  it('decides an id after pending_grace_seconds, not after a fixed quarter of an hour, and takes no grace under 300 seconds or over a day (G6)', async () => {
    expect(() => gmailSettingsFrom({ pending_grace_seconds: '60' })).toThrow('Gmail setting pending_grace_seconds: a whole number from 300 to 86400 (default 900), got "60"');
    expect(() => gmailSettingsFrom({ pending_grace_seconds: '86401' })).toThrow('from 300 to 86400');
    clock = T0 + 301 * 1000;
    const { client } = fakeClient({ messages: [], search: [] });
    const source = new GmailPollSource(async () => asClient(client), { settings: gmailSettingsFrom({ pending_grace_seconds: '300' }) });
    const answer = await source.poll({ edge: 'Messages', filter: QUERY, cursor: { ...MARK, pending: [{ id: 'internal', firstSeenAt: new Date(T0).toISOString() }] } });
    expect(answer.cursor).not.toHaveProperty('pending');
  });

  it('never holds anything pending when the listen has no query', async () => {
    const { source, calls } = pollWith({
      messages: [wireMessage('m1')],
      history: { INBOX: [{ added: [added('m1', '4001')], historyId: '5000' }] },
    });
    const answer = await source.poll({ edge: 'Messages', filter: INBOX, cursor: MARK });
    expect(calls.list).toEqual([]);
    expect(answer.cursor).not.toHaveProperty('pending');
  });

  it('reads a cursor written before pending existed, and skips a malformed entry', async () => {
    const { source } = pollWith({ messages: [], search: [] });
    const old = await source.poll({ edge: 'Messages', filter: QUERY, cursor: MARK });
    expect(old.cursor).toMatchObject({ historyId: '5000' });
    expect(old.cursor).not.toHaveProperty('pending');

    const odd = await source.poll({ edge: 'Messages', filter: QUERY, cursor: { ...MARK, pending: [{ id: 'ok', firstSeenAt: new Date(T0).toISOString() }, { id: 3 }, 'x'] } });
    expect(odd.cursor).toMatchObject({ pending: [{ id: 'ok' }] });
  });
});

describe('a listen on Labelings', () => {
  const labelling = (id: string, label: string, historyId: string): GmailLabelAddition => ({ id, threadId: `thread-${id}`, historyId, label });

  it('hears each label added, with its type and the message’s fields, about the message', async () => {
    const { source, calls } = pollWith({
      messages: [wireMessage('m1', ['INBOX', 'Label_deals'])],
      history: { Label_deals: [{ added: [], labelled: [labelling('m1', 'Label_deals', '4001')], historyId: '5000' }] },
    });
    const answer = await source.poll({ edge: 'Labelings', filter: cmp('Label', 'eq', 'Deals'), cursor: MARK });

    expect(calls.history).toEqual([{ startHistoryId: '4000', labelId: 'Label_deals', types: ['labelAdded'] }]);
    expect(answer.arrivals).toEqual([
      expect.objectContaining({
        edge: 'Labelings',
        identity: 'm1:Label_deals:4001',
        about: { recordType: 'Message', externalId: 'm1' },
        takenApplied: true,
        landing: expect.objectContaining({
          recordType: 'Labeling',
          fields: expect.objectContaining({ Id: 'm1:Label_deals:4001', Label: 'Deals', 'Label Type': 'user', Subject: 'About m1', 'Message Id': 'm1' }),
        }),
      }),
    ]);
  });

  it('carries the label by name, a system label as Gmail names it, whichever way the listen wrote the label', async () => {
    const { source } = pollWith({
      messages: [wireMessage('m1', ['INBOX', 'Label_deals', 'STARRED'])],
      history: { '*': [{ added: [], labelled: [labelling('m1', 'STARRED', '4001'), labelling('m1', 'Label_deals', '4002')], historyId: '5000' }] },
    });
    const answer = await source.poll({ edge: 'Labelings', cursor: MARK });
    expect(landed(answer).map((a) => [a.identity, a.landing.fields['Label']])).toEqual([
      ['m1:STARRED:4001', 'STARRED'],
      ['m1:Label_deals:4002', 'Deals'],
    ]);

    const byId = pollWith({
      messages: [wireMessage('m1', ['Label_deals'])],
      history: { Label_deals: [{ added: [], labelled: [labelling('m1', 'Label_deals', '4002')], historyId: '5000' }] },
    });
    const named = await byId.source.poll({ edge: 'Labelings', filter: cmp('Label', 'eq', 'Label_deals'), cursor: MARK });
    expect(landed(named).map((a) => a.landing.fields['Label'])).toEqual(['Deals']);
  });

  it('resolves a label named in the filter to its id upstream: history is read by the id, and a second comparison on Label is judged by name', async () => {
    const { source, calls } = pollWith({
      messages: [wireMessage('m1', ['Label_deals', 'Label_other'])],
      history: {
        Label_deals: [{ added: [], labelled: [labelling('m1', 'Label_deals', '4001')], historyId: '5000' }],
        Label_other: [{ added: [], labelled: [labelling('m1', 'Label_other', '4002')], historyId: '5000' }],
      },
    });
    const answer = await source.poll({
      edge: 'Labelings',
      filter: and(cmp('Label', 'in', ['Deals', 'Other']), cmp('Label', 'eq', 'Other')),
      cursor: MARK,
    });
    expect(calls.history.map((h) => h.labelId)).toEqual(['Label_deals', 'Label_other']);
    expect(ids(answer)).toEqual(['m1:Label_other:4002']);
  });

  it('counts only the labels the listen names: another label added to the same message is not one', async () => {
    const { source } = pollWith({
      messages: [wireMessage('m1', ['INBOX', 'Label_deals', 'STARRED'])],
      history: { Label_deals: [{ added: [], labelled: [labelling('m1', 'STARRED', '4001'), labelling('m1', 'Label_deals', '4002')], historyId: '5000' }] },
    });
    const answer = await source.poll({ edge: 'Labelings', filter: cmp('Label', 'eq', 'Deals'), cursor: MARK });
    expect(ids(answer)).toEqual(['m1:Label_deals:4002']);
  });

  it('with no Label, reads the whole mailbox; Label Type == "user" keeps the mailbox’s own labels', async () => {
    const { source, calls } = pollWith({
      messages: [wireMessage('m1', ['INBOX', 'STARRED', 'Label_deals'])],
      history: { '*': [{ added: [], labelled: [labelling('m1', 'STARRED', '4001'), labelling('m1', 'Label_deals', '4002')], historyId: '5000' }] },
    });
    const answer = await source.poll({ edge: 'Labelings', filter: cmp('Label Type', 'eq', 'user'), cursor: MARK });
    expect(calls.history[0]).toEqual({ startHistoryId: '4000', types: ['labelAdded'] });
    expect(ids(answer)).toEqual(['m1:Label_deals:4002']);
    // The STARRED addition is judged before its message is fetched.
    expect(calls.get).toEqual(['m1']);
  });

  it('hears a label removed and added again as a second labeling', async () => {
    const { source } = pollWith({
      messages: [wireMessage('m1', ['Label_deals'])],
      history: { Label_deals: [{ added: [], labelled: [labelling('m1', 'Label_deals', '4001'), labelling('m1', 'Label_deals', '4007')], historyId: '5000' }] },
    });
    const answer = await source.poll({ edge: 'Labelings', filter: cmp('Label', 'eq', 'Label_deals'), cursor: MARK });
    expect(ids(answer)).toEqual(['m1:Label_deals:4001', 'm1:Label_deals:4007']);
  });

  it('narrows by its Query, dropping a message the query does not admit; a deleted message is skipped', async () => {
    const { source } = pollWith({
      messages: [wireMessage('acme'), wireMessage('other')],
      history: { Label_deals: [{ added: [], labelled: [labelling('acme', 'Label_deals', '4001'), labelling('other', 'Label_deals', '4002'), labelling('gone', 'Label_deals', '4003')], historyId: '5000' }] },
      search: [{ id: 'acme' }, { id: 'gone' }],
    });
    const answer = await source.poll({ edge: 'Labelings', filter: and(cmp('Label', 'eq', 'Deals'), cmp('Query', 'eq', 'from:acme')), cursor: MARK });
    expect(ids(answer)).toEqual(['acme:Label_deals:4001']);
    expect(landed(answer)[0]?.landing.fields).toMatchObject({ Query: 'from:acme' });
  });

  it('reads only label additions: a message arriving is not a labeling', async () => {
    const { source, calls } = pollWith({
      messages: [wireMessage('m1')],
      history: { '*': [{ added: [added('m1', '4001')], historyId: '5000' }] },
    });
    const answer = await source.poll({ edge: 'Labelings', cursor: MARK });
    expect(calls.history[0]?.types).toEqual(['labelAdded']);
    expect(answer.arrivals).toEqual([]);
  });

  it('fails the poll on a label the mailbox does not have, naming the ones it does', async () => {
    const { source } = pollWith({ messages: [] });
    await expect(source.poll({ edge: 'Labelings', filter: cmp('Label', 'eq', 'Dealz') })).rejects.toThrow(
      "a Gmail listen names the label 'Dealz', which nemo@example.com does not have — its labels are Deals, Other (or a system label such as INBOX)",
    );
  });
});

describe('the settings poll_batch and resync_hours', () => {
  const many = (count: number) => Array.from({ length: count }, (_, i) => added(`m${i}`, String(4001 + i)));

  it('poll_batch stays 100: a poll takes a hundred changes and the rest waits', async () => {
    const refs = many(150);
    const { source } = pollWith({ messages: refs.map((ref) => wireMessage(ref.id)), history: { INBOX: [{ added: refs }, { added: [], historyId: '5000' }] } });
    const answer = await source.poll({ edge: 'Messages', filter: INBOX, cursor: MARK });
    expect(answer.arrivals).toHaveLength(100);
  });

  it('poll_batch given as 40: a poll takes forty, and a search is asked 40 at a time', async () => {
    const refs = many(150);
    const { client, calls } = fakeClient({ messages: refs.map((ref) => wireMessage(ref.id)), history: { INBOX: [{ added: refs }, { added: [], historyId: '5000' }] } });
    const source = new GmailPollSource(async () => asClient(client), { settings: gmailSettingsFrom({ poll_batch: '40' }) });
    const answer = await source.poll({ edge: 'Messages', filter: INBOX, cursor: MARK });
    expect(answer.arrivals).toHaveLength(40);
    expect(answer.cursor).toMatchObject({ historyId: '4040' });
    const expired = fakeClient({ messages: [], historyExpired: true });
    await new GmailPollSource(async () => asClient(expired.client), { settings: gmailSettingsFrom({ poll_batch: '40' }) }).poll({ edge: 'Messages', filter: INBOX, cursor: MARK });
    expect(expired.calls.list[0]?.maxResults).toBe(40);
  });

  it.each(['0', '501', '1.5', 'many'])('poll_batch of %j is refused by name', (raw) => {
    expect(() => gmailSettingsFrom({ poll_batch: raw })).toThrow('Gmail setting poll_batch: a whole number from 1 to 500 (default 100)');
  });

  describe('resync_hours', () => {
    const NOW = Date.UTC(2026, 8, 28, 12, 0);
    beforeEach(() => void jest.spyOn(Date, 'now').mockImplementation(() => NOW));
    afterEach(() => jest.restoreAllMocks());

    const searchedFrom = async (settings: Record<string, string>) => {
      const { client, calls } = fakeClient({ messages: [], historyExpired: true });
      const source = new GmailPollSource(async () => asClient(client), { settings: gmailSettingsFrom(settings) });
      await source.poll({ edge: 'Messages', filter: INBOX, cursor: { historyId: '4000' } });
      return Number(/after:(\d+)/.exec(calls.list[0]?.query ?? '')?.[1]);
    };

    it('stays 24 hours back from now, less the overlap, when the checkpoint holds no last seen time', async () => {
      expect(await searchedFrom({})).toBe(NOW / 1000 - 24 * 3600 - 900);
    });

    it('is the setting when given', async () => {
      expect(await searchedFrom({ resync_hours: '72' })).toBe(NOW / 1000 - 72 * 3600 - 900);
    });

    it.each(['0', '745', '1.5', 'days'])('%j is refused by name', (raw) => {
      expect(() => gmailSettingsFrom({ resync_hours: raw })).toThrow('Gmail setting resync_hours: a whole number from 1 to 744 (default 24)');
    });
  });
});
