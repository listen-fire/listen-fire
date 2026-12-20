// A read that Slack answers in pages returns every page, or fails naming what
// it was reading and the setting that raises the ceiling. Nothing is returned
// short.

import { parseMovementExpression } from 'movement-lang';
import { makeMetaPosition, makeStablePosition } from 'movement-engine/public/catalog';

import { DEFAULT_SLACK_READ_LIMITS, finalizeMessageText, readLimitsFrom, type SlackReadLimits } from '../index';
import { SLACK_CHANNEL_TYPE_ID } from '../read_graph';
import { createUnifiedMessage } from '../write';
import { pagedSlack } from './paged_slack';

const silent = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };
const limits = (over: Partial<SlackReadLimits> = {}): SlackReadLimits => ({ ...DEFAULT_SLACK_READ_LIMITS, ...over });

const user = (n: number) => ({ id: `U${n}`, name: `user${n}`, real_name: `User ${n}`, profile: { display_name: `user ${n}` } });
const channel = makeStablePosition({ adapterType: 'slack', recordType: 'Channel', recordId: 'C1', data: { id: 'C1', name: 'deals' } });

describe('the members of a channel', () => {
  it('are every page of conversations.members, not the first', async () => {
    const slack = pagedSlack({ members: Array.from({ length: 2500 }, (_, n) => `U${n}`), users: Array.from({ length: 2500 }, (_, n) => user(n)) });
    const members = await slack.adapterWith().getRelated({ position: channel, fieldId: 'Members', direction: 'outgoing' });
    expect(members).toHaveLength(2500);
    expect(slack.count('conversations.members')).toBe(3);
    expect(slack.count('users.list')).toBe(3);
  });

  it('read past member_pages fail naming the channel, the pages and the setting', async () => {
    const slack = pagedSlack({ members: Array.from({ length: 2500 }, (_, n) => `U${n}`), users: [] });
    await expect(slack.adapterWith(limits({ memberPages: 2 })).getRelated({ position: channel, fieldId: 'Members', direction: 'outgoing' })).rejects.toThrow(
      /reading the members of channel C1 stopped after 2 pages \(2000 items\) with more still to read.*member_pages \(now 2\)/,
    );
    expect(slack.count('conversations.members')).toBe(2);
  });

  it('read with a cursor Slack gives twice fail by name, after two requests, not a hundred', async () => {
    const slack = pagedSlack({ members: Array.from({ length: 3000 }, (_, n) => `U${n}`), users: [], repeatsCursorOn: 'conversations.members' });
    await expect(slack.adapterWith().getRelated({ position: channel, fieldId: 'Members', direction: 'outgoing' })).rejects.toThrow(/reading the members of channel C1 was given the same cursor twice/);
    expect(slack.count('conversations.members')).toBeLessThan(5);
  });
});

describe('the users of the workspace', () => {
  it('are every page of users.list', async () => {
    const slack = pagedSlack({ users: Array.from({ length: 2300 }, (_, n) => user(n)) });
    const users = await slack.adapterWith().getRelated({ position: makeMetaPosition('slack'), fieldId: 'Users', direction: 'outgoing' });
    expect(users).toHaveLength(2300);
    expect(slack.count('users.list')).toBe(3);
  });

  it('read past user_pages fail naming the setting', async () => {
    const slack = pagedSlack({ users: Array.from({ length: 2300 }, (_, n) => user(n)) });
    await expect(slack.adapterWith(limits({ userPages: 1 })).getRelated({ position: makeMetaPosition('slack'), fieldId: 'Users', direction: 'outgoing' })).rejects.toThrow(
      /reading the workspace's users stopped after 1 pages \(1000 items\).*user_pages \(now 1\)/,
    );
  });
});

describe('the roster a mention is resolved against', () => {
  it('holds the members past the first page, so the one named there is tagged', async () => {
    const slack = pagedSlack({
      members: Array.from({ length: 1500 }, (_, n) => `U${n}`),
      users: Array.from({ length: 1500 }, (_, n) => user(n)),
    });
    const text = await finalizeMessageText({ client: slack.client, channelId: 'C1', text: 'hello @[User 1400]', limits: limits() });
    expect(text).toBe('hello <@U1400>');
  });

  it('fails the write by name when the roster is longer than the pages allowed, and does not post it untagged', async () => {
    const slack = pagedSlack({ members: Array.from({ length: 1500 }, (_, n) => `U${n}`), users: Array.from({ length: 1500 }, (_, n) => user(n)) });
    await expect(finalizeMessageText({ client: slack.client, channelId: 'C1', text: 'hello @[User 1400]', limits: limits({ userPages: 1 }) })).rejects.toThrow(/user_pages/);
  });

  it('fails the write as not applied, naming the mention, when Slack refuses the list of users', async () => {
    const slack = pagedSlack({ members: ['U1'], users: [user(1)], refuses: { method: 'users.list', error: 'missing_scope' } });
    const written = finalizeMessageText({ client: slack.client, channelId: 'C1', text: 'hello @[User 1]', limits: limits() });
    await expect(written).rejects.toThrow(/@\[User 1\] could not be tagged.*missing_scope.*nothing was posted/s);
    await expect(written).rejects.toMatchObject({ writeOutcome: 'not_applied' });
  });
});

describe('a write whose roster cannot be read posts nothing', () => {
  const host = { log: silent, fetch: async (): Promise<Response> => { throw new Error('no upload'); }, files: { read: (): AsyncIterable<Uint8Array> => ({ [Symbol.asyncIterator]: () => { throw new Error('no files'); } }) } };

  it.each(['users.list', 'conversations.members'])('Slack refusing %s fails the write as not applied, and no message is sent', async (method) => {
    const slack = pagedSlack({ members: ['U1'], users: [user(1)], refuses: { method, error: 'missing_scope' } });
    const written = createUnifiedMessage({ client: slack.client, host, anchor: { kind: 'post', channelId: 'C1' }, fields: { text: 'hello @[User 1]' } });
    await expect(written).rejects.toThrow(/@\[User 1\] could not be tagged.*missing_scope.*nothing was posted/s);
    await expect(written).rejects.toMatchObject({ writeOutcome: 'not_applied' });
    expect(slack.count('chat.postMessage')).toBe(0);
  });
});

const message = (n: number) => ({ ts: `${1700000000 + n}.000100`, user: 'U1', text: `message ${n}` });
const history = (count: number) => Array.from({ length: count }, (_, n) => message(count - n));

describe('the history of a channel with no time bound', () => {
  const read = (adapter: ReturnType<ReturnType<typeof pagedSlack>['adapterWith']>, limit?: number) =>
    adapter.getRelated({ position: channel, fieldId: 'Messages', direction: 'outgoing', ...(limit !== undefined ? { limit } : {}) });

  it('is every page, where it used to be the first 200', async () => {
    const slack = pagedSlack({ history: history(450) });
    expect(await read(slack.adapterWith())).toHaveLength(450);
    expect(slack.count('conversations.history')).toBe(3);
  });

  it('stops at the LIMIT the program gave, after the page that holds it', async () => {
    const slack = pagedSlack({ history: history(5000) });
    expect(await read(slack.adapterWith(), 10)).toHaveLength(10);
    expect(slack.count('conversations.history')).toBe(1);
  });

  it('read past history_pages fails naming the channel, the pages and the setting', async () => {
    const slack = pagedSlack({ history: history(900) });
    await expect(read(slack.adapterWith(limits({ historyPages: 3 })))).rejects.toThrow(
      /reading the history of channel C1 stopped after 3 pages \(600 items\) with more still to read.*history_pages \(now 3\)/,
    );
    expect(slack.count('conversations.history')).toBe(3);
  });

  it('read with a cursor Slack gives twice fails by name', async () => {
    const slack = pagedSlack({ history: history(900), repeatsCursorOn: 'conversations.history' });
    await expect(read(slack.adapterWith())).rejects.toThrow(/reading the history of channel C1 was given the same cursor twice/);
  });

  it('is 5000 messages at the default, and the 5001st fails the read', async () => {
    const slack = pagedSlack({ history: history(5000) });
    expect(await read(slack.adapterWith())).toHaveLength(5000);
    expect(slack.count('conversations.history')).toBe(25);
    const more = pagedSlack({ history: history(5001) });
    await expect(read(more.adapterWith())).rejects.toThrow(/history_pages \(now 25\)/);
  });
});

describe('the history of a channel, a page at a time (as the engine reads a walk it may stop early)', () => {
  // A WHERE Slack cannot apply (it filters by time only): the engine withholds the LIMIT, applies both, and stops paging when it has its matches.
  const parsed = parseMovementExpression('ch-[m:Messages WHERE `User` == "U1"]->.`Message`');
  const step = parsed.type === 'traverse' ? parsed.steps.at(-1) : undefined;
  const where = step?.type === 'edge' ? step.expressionFilter : undefined;
  const page = (adapter: ReturnType<ReturnType<typeof pagedSlack>['adapterWith']>, cursor?: unknown) =>
    adapter.iterateRelatedPage({ position: channel, fieldId: 'Messages', direction: 'outgoing', ...(where !== undefined ? { where } : {}) }, cursor);

  it('answers one page of history per call, with a cursor to the next, so a walk that has its matches reads no further', async () => {
    const slack = pagedSlack({ history: history(6000) });
    const adapter = slack.adapterWith();
    const first = await page(adapter);
    expect(first.items).toHaveLength(200);
    expect(first.nextCursor).toBeDefined();
    const second = await page(adapter, first.nextCursor);
    expect(second.items).toHaveLength(200);
    expect(slack.count('conversations.history')).toBe(2);
  });

  it('past history_pages fails by name, as the whole read does', async () => {
    const slack = pagedSlack({ history: history(900) });
    const adapter = slack.adapterWith(limits({ historyPages: 2 }));
    const first = await page(adapter);
    await expect(page(adapter, first.nextCursor)).rejects.toThrow(/reading the history of channel C1 stopped after 2 pages \(400 items\) with more still to read.*history_pages \(now 2\)/);
  });

  it('ends at the last page with no cursor', async () => {
    const slack = pagedSlack({ history: history(150) });
    const only = await page(slack.adapterWith());
    expect(only.items).toHaveLength(150);
    expect(only.nextCursor).toBeUndefined();
  });
});

const reply = (n: number) => ({ ts: `1700000000.${String(n).padStart(6, '0')}`, thread_ts: '1700000000.000000', user: 'U1', text: `reply ${n}` });
const root = makeStablePosition({ adapterType: 'slack', recordType: 'Message', recordId: 'C1:1700000000.000000', data: { channel: 'C1', ts: '1700000000.000000', text: 'root' } });

describe('the replies to a message', () => {
  const read = (adapter: ReturnType<ReturnType<typeof pagedSlack>['adapterWith']>) => adapter.getRelated({ position: root, fieldId: 'Replies', direction: 'outgoing' });

  it('are every page, the root left out', async () => {
    const slack = pagedSlack({ replies: [{ ts: '1700000000.000000', text: 'root' }, ...Array.from({ length: 450 }, (_, n) => reply(n + 1))] });
    expect(await read(slack.adapterWith())).toHaveLength(450);
    expect(slack.count('conversations.replies')).toBe(3);
  });

  it('past replies_pages fail naming the thread, the pages and the setting', async () => {
    const slack = pagedSlack({ replies: Array.from({ length: 900 }, (_, n) => reply(n)) });
    await expect(read(slack.adapterWith(limits({ repliesPages: 2 })))).rejects.toThrow(
      /reading the replies to 1700000000.000000 in channel C1 stopped after 2 pages \(400 items\) with more still to read.*replies_pages \(now 2\)/,
    );
    expect(slack.count('conversations.replies')).toBe(2);
  });

  it('given a cursor twice fail by name', async () => {
    const slack = pagedSlack({ replies: Array.from({ length: 900 }, (_, n) => reply(n)), repeatsCursorOn: 'conversations.replies' });
    await expect(read(slack.adapterWith())).rejects.toThrow(/was given the same cursor twice/);
  });
});

describe('the workspace\'s channels', () => {
  const channels = (count: number) => Array.from({ length: count }, (_, n) => ({ id: `C${n}`, name: `channel-${n}` }));
  const read = (adapter: ReturnType<ReturnType<typeof pagedSlack>['adapterWith']>) => adapter.getRelated({ position: makeMetaPosition('slack'), fieldId: 'Channels', direction: 'outgoing' });

  it('are every page of conversations.list', async () => {
    const slack = pagedSlack({ channels: channels(2300) });
    expect(await read(slack.adapterWith())).toHaveLength(2300);
    expect(slack.count('conversations.list')).toBe(3);
  });

  it('past channel_pages fail naming the setting, and are not read as a list with channels missing', async () => {
    const slack = pagedSlack({ channels: channels(2300) });
    await expect(read(slack.adapterWith(limits({ channelPages: 2 })))).rejects.toThrow(
      /reading the workspace's channels stopped after 2 pages \(2000 items\) with more still to read.*channel_pages \(now 2\)/,
    );
  });
});

describe('the channel type\'s description', () => {
  const nameOf = async (slack: ReturnType<typeof pagedSlack>, over?: SlackReadLimits) => {
    const descriptor = await slack.adapterWith(over).describe(SLACK_CHANNEL_TYPE_ID);
    return descriptor?.fields.find((field) => field.fieldId === 'name');
  };
  const channels = (count: number) => Array.from({ length: count }, (_, n) => ({ id: `C${n}`, name: `channel-${n}` }));

  it('offers every channel when the list fits the pages allowed', async () => {
    const field = await nameOf(pagedSlack({ channels: channels(1500) }));
    expect(field?.knownValues).toHaveLength(1500);
    expect(field?.description).toContain('This workspace has 1500 channels');
  });

  it('says the list was not read, naming the setting, rather than offering the channels it had as all of them', async () => {
    const field = await nameOf(pagedSlack({ channels: channels(2300) }), limits({ channelPages: 1 }));
    expect(field?.knownValues).toBeUndefined();
    expect(field?.description).toContain('Channel listing unavailable');
    expect(field?.description).toContain('channel_pages (now 1)');
  });
});

describe('the read settings', () => {
  it('default to 100 pages of members, 50 of users, 25 of history, 25 of replies and 50 of channels', () => {
    expect(readLimitsFrom({})).toEqual({ memberPages: 100, userPages: 50, historyPages: 25, repliesPages: 25, channelPages: 50 });
  });

  it.each(['0', 'many', '1.5', '', '1e3', '0x10', ' 7'])('refuse member_pages %j naming it', (raw) => {
    expect(() => readLimitsFrom({ member_pages: raw })).toThrow(/the setting member_pages must be a whole number, at least 1/);
  });
});
