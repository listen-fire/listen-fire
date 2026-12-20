// A read that Slack answers in pages returns every page, or fails naming what
// it was reading and the setting that raises the ceiling. Nothing is returned
// short.

import { makeMetaPosition, makeStablePosition } from 'movement-engine/public/catalog';

import { DEFAULT_SLACK_READ_LIMITS, finalizeMessageText, readLimitsFrom, type SlackReadLimits } from '../index';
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
    const text = await finalizeMessageText({ client: slack.client, channelId: 'C1', text: 'hello @[User 1400]', log: silent, limits: limits() });
    expect(text).toBe('hello <@U1400>');
  });

  it('fails the write by name when the roster is longer than the pages allowed, and does not post it untagged', async () => {
    const slack = pagedSlack({ members: Array.from({ length: 1500 }, (_, n) => `U${n}`), users: Array.from({ length: 1500 }, (_, n) => user(n)) });
    await expect(finalizeMessageText({ client: slack.client, channelId: 'C1', text: 'hello @[User 1400]', log: silent, limits: limits({ userPages: 1 }) })).rejects.toThrow(/user_pages/);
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

describe('the read settings', () => {
  it('default to 100 pages of members, 50 of users and 25 of history', () => {
    expect(readLimitsFrom({})).toEqual({ memberPages: 100, userPages: 50, historyPages: 25 });
  });

  it.each(['0', 'many', '1.5', ''])('refuse member_pages %j naming it', (raw) => {
    expect(() => readLimitsFrom({ member_pages: raw })).toThrow(/the setting member_pages must be a whole number, at least 1/);
  });
});
