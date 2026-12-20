// A Slack that serves its lists in pages, for the tests of reads that follow a
// cursor. It answers a bounded number of requests and then throws, so a read
// that does not end fails the test in a moment.

import { SlackAdapter, createSlackClient, type SlackReadLimits } from '../index';

const silent = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

export interface PagedData {
  /** `conversations.members`: user ids. */
  members?: string[];
  /** `users.list`: user records. */
  users?: unknown[];
  /** `conversations.history`: messages, newest first. */
  history?: unknown[];
  /** `conversations.replies`: the root first. */
  replies?: unknown[];
  /** `conversations.list`: channels. */
  channels?: unknown[];
  /** The method whose next page asks for the cursor it was just given. */
  repeatsCursorOn?: string;
  /** A method Slack refuses, and the error it names. */
  refuses?: { method: string; error: string };
}

/** The client keeps a read for a minute per token, so each fake gets a token of its own. */
let fakes = 0;

/** The answers' own page size where the request names none. */
const DEFAULT_PAGE = 100;

export function pagedSlack(data: PagedData, options: { bound?: number } = {}) {
  const bound = options.bound ?? 120;
  const requests: Array<{ method: string; params: URLSearchParams }> = [];
  const methodsOf = (method: string): unknown[] | undefined => {
    switch (method) {
      case 'conversations.members': return data.members;
      case 'users.list': return data.users;
      case 'conversations.history': return data.history;
      case 'conversations.replies': return data.replies;
      case 'conversations.list': return data.channels;
      default: return undefined;
    }
  };
  const key = (method: string): string => (method === 'conversations.members' || method === 'users.list' ? 'members' : method === 'conversations.list' ? 'channels' : 'messages');
  const slackFetch: typeof fetch = async (input, init) => {
    const method = String(input).split('/').pop() ?? '';
    const params = new URLSearchParams(typeof init?.body === 'string' ? init.body : '');
    requests.push({ method, params });
    if (requests.length > bound) throw new Error(`the fake Slack answers no more than ${bound} requests`);
    if (data.refuses?.method === method) return Response.json({ ok: false, error: data.refuses.error });
    const all = methodsOf(method);
    if (all === undefined) return Response.json({ ok: true });
    const at = params.get('cursor') === null ? 0 : Number(params.get('cursor')?.replace('c', ''));
    const size = Math.min(Number(params.get('limit') ?? DEFAULT_PAGE), 1000);
    const next = at + size < all.length ? `c${at + size}` : '';
    const repeated = data.repeatsCursorOn === method && at > 0 ? params.get('cursor') ?? '' : next;
    return Response.json({ ok: true, [key(method)]: all.slice(at, at + size), response_metadata: { next_cursor: repeated } });
  };
  const client = createSlackClient({ token: `xoxb-paged-${(fakes += 1)}`, baseUrl: 'http://slack.test/api/', fetch: slackFetch });
  const adapterWith = (readLimits?: SlackReadLimits) =>
    new SlackAdapter({
      client: async () => client,
      missingClient: () => 'no client',
      tenant: 't',
      log: silent,
      fetch: slackFetch,
      files: { read: async function* () {} },
      compose: async () => '',
      ...(readLimits !== undefined ? { readLimits } : {}),
    });
  const count = (method: string): number => requests.filter((request) => request.method === method).length;
  return { client, adapterWith, requests, count };
}
