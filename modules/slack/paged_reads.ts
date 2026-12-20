// Reads of Slack that come in pages: members, users, history, replies, the
// channel list. A read returns everything or fails naming what it was reading,
// how far it got and the setting that raises the ceiling; it never returns the
// pages it had. The ceilings are settings, read once per call; a value that is
// not a whole number of at least 1 fails the call naming the setting.

import type { AdapterModuleDefinition } from 'module-kit/define';

import type { SlackAPIClient } from './api_client';

/** A paged read that stopped by name: Slack gave a cursor twice, or more pages than the setting allows. */
export class SlackPageLimitError extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'SlackPageLimitError';
  }
}

export interface SlackReadLimits {
  /** `member_pages`: pages of 1000 members of one channel. */
  memberPages: number;
  /** `user_pages`: pages of 1000 users of the workspace. */
  userPages: number;
  /** `history_pages`: pages of 200 messages of one channel's history. */
  historyPages: number;
  /** `replies_pages`: pages of 200 replies of one thread. */
  repliesPages: number;
  /** `channel_pages`: pages of 1000 channels of the workspace. */
  channelPages: number;
}

export const DEFAULT_SLACK_READ_LIMITS: SlackReadLimits = { memberPages: 100, userPages: 50, historyPages: 25, repliesPages: 25, channelPages: 50 };

export const SLACK_READ_LIMIT_DECLARATIONS: NonNullable<AdapterModuleDefinition['settings']> = [
  { name: 'member_pages', label: `The most pages of 1000 members one read of a channel's members takes (${DEFAULT_SLACK_READ_LIMITS.memberPages})`, optional: true },
  { name: 'user_pages', label: `The most pages of 1000 users one read of the workspace's users takes (${DEFAULT_SLACK_READ_LIMITS.userPages})`, optional: true },
  { name: 'history_pages', label: `The most pages of 200 messages one read of a channel's Messages takes (${DEFAULT_SLACK_READ_LIMITS.historyPages})`, optional: true },
  { name: 'replies_pages', label: `The most pages of 200 replies one read of a thread's Replies takes (${DEFAULT_SLACK_READ_LIMITS.repliesPages})`, optional: true },
  { name: 'channel_pages', label: `The most pages of 1000 channels one read of the workspace's channels takes (${DEFAULT_SLACK_READ_LIMITS.channelPages})`, optional: true },
];

export function readLimitsFrom(settings: Readonly<Record<string, string | undefined>>): SlackReadLimits {
  const setting = (name: string, fallback: number) => {
    const raw = settings[name];
    if (raw === undefined) return fallback;
    const parsed = /^[0-9]+$/.test(raw) ? Number(raw) : NaN;
    if (!Number.isSafeInteger(parsed) || parsed < 1) {
      throw new Error(`@lf/slack: the setting ${name} must be a whole number, at least 1; it is ${JSON.stringify(raw)}.`);
    }
    return parsed;
  };
  return {
    memberPages: setting('member_pages', DEFAULT_SLACK_READ_LIMITS.memberPages),
    userPages: setting('user_pages', DEFAULT_SLACK_READ_LIMITS.userPages),
    historyPages: setting('history_pages', DEFAULT_SLACK_READ_LIMITS.historyPages),
    repliesPages: setting('replies_pages', DEFAULT_SLACK_READ_LIMITS.repliesPages),
    channelPages: setting('channel_pages', DEFAULT_SLACK_READ_LIMITS.channelPages),
  };
}

/** A read Slack gave the same cursor twice: it would never end. */
export function repeatedCursor(read: { what: string; pages: number; items: number }): SlackPageLimitError {
  return new SlackPageLimitError(`@lf/slack: reading ${read.what} was given the same cursor twice, after ${read.pages} pages and ${read.items} items, so it cannot tell where the rest is.`);
}

/** A read that took the pages its setting allows with Slack naming another. */
export function pastTheCeiling(read: { what: string; setting: string; pages: number; items: number }): SlackPageLimitError {
  return new SlackPageLimitError(
    `@lf/slack: reading ${read.what} stopped after ${read.pages} pages (${read.items} items) with more still to read. Raise the setting ${read.setting} (now ${read.pages}) to read more.`,
  );
}

/**
 * Every page of a read, following the cursor Slack gives to the end. Stops
 * early only when `enough` is true of what was read so far (a LIMIT the program
 * gave). Fails by name when Slack gives the same cursor twice, or when the
 * pages allowed are read and Slack still names another.
 */
export async function readAllPages<T>(input: {
  /** What is being read, as it reads in the sentence "reading ...". */
  what: string;
  /** The setting that raises `pages`. */
  setting: string;
  pages: number;
  read: (cursor: string | undefined) => Promise<{ items: readonly T[]; next: string | undefined }>;
  enough?: (read: number) => boolean;
}): Promise<T[]> {
  const all: T[] = [];
  const sent = new Set<string>();
  let cursor: string | undefined;
  for (let page = 1; ; page++) {
    const { items, next } = await input.read(cursor);
    all.push(...items);
    if (next === undefined || next === '') return all;
    if (input.enough?.(all.length) === true) return all;
    if (sent.has(next)) throw repeatedCursor({ what: input.what, pages: page, items: all.length });
    if (page >= input.pages) throw pastTheCeiling({ what: input.what, setting: input.setting, pages: input.pages, items: all.length });
    sent.add(next);
    cursor = next;
  }
}

/** The ids of every member of a channel. */
export async function readChannelMemberIds(input: { client: SlackAPIClient; channelId: string; limits: SlackReadLimits }): Promise<string[]> {
  const members = await readAllPages<unknown>({
    what: `the members of channel ${input.channelId}`,
    setting: 'member_pages',
    pages: input.limits.memberPages,
    read: async (cursor) => {
      const page = await input.client.api.conversations.members({ channel: input.channelId, limit: PAGE_SIZE, ...(cursor !== undefined ? { cursor } : {}) });
      return { items: page.members ?? [], next: page.response_metadata?.next_cursor };
    },
  });
  return members.filter((id): id is string => typeof id === 'string');
}

/** Every user of the workspace, as `users.list` gives them. */
export async function readAllUsers(input: { client: SlackAPIClient; limits: SlackReadLimits }): Promise<unknown[]> {
  return readAllPages<unknown>({
    what: "the workspace's users",
    setting: 'user_pages',
    pages: input.limits.userPages,
    read: async (cursor) => {
      const page = await input.client.api.users.list({ limit: PAGE_SIZE, ...(cursor !== undefined ? { cursor } : {}) });
      return { items: page.members ?? [], next: page.response_metadata?.next_cursor };
    },
  });
}

/** Slack's most per page for both reads. */
const PAGE_SIZE = 1000;
