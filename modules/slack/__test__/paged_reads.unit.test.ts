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

describe('the read settings', () => {
  it('default to 100 pages of members and 50 of users', () => {
    expect(readLimitsFrom({})).toEqual({ memberPages: 100, userPages: 50 });
  });

  it.each(['0', 'many', '1.5', ''])('refuse member_pages %j naming it', (raw) => {
    expect(() => readLimitsFrom({ member_pages: raw })).toThrow(/the setting member_pages must be a whole number, at least 1/);
  });
});
