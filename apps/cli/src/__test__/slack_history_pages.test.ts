// A channel's `Messages` through the built listen-fire and the Slack component,
// against the fake Slack's paged history. A walk of 1,001 messages answers
// every one of them. A walk with a WHERE Slack cannot apply and a LIMIT, on a
// channel past `history_pages`, ends at the page that holds its matches
// instead of failing on the whole history.

import './no_module_process';

import assert from 'node:assert/strict';
import { test } from 'node:test';

import { lf } from './interactive';
import { within } from './step_helpers';
import { HEADER, forgetSlackCalls, seedSlack, slackCalls, slackWorld } from './slack_world';

const program = (fn: string, walk: string) => `${HEADER}
function ${fn}(run: <manual-[:Invocations]->>) {
  channel = only(chat-[ch:Channels WHERE ch.Name == "busy"]->)
  if (channel == null) { fail("no channel busy") }
  return { texts: ${walk}.Message }
}

listen to manual-[:Invocations]-> fire ${fn}
`;

async function run(dir: string, ...args: string[]): Promise<{ code: number; out: string }> {
  const running = lf(dir, args);
  try {
    return await within(args.join(' '), running.done);
  } catch (e) {
    running.stop();
    throw e;
  }
}

/** What the latest run of `fn` returned, as `listen-fire runs show --json` gives it. */
async function returned(dir: string, fn: string): Promise<{ texts: string[] }> {
  const runs = await run(dir, 'runs');
  const id = runs.out.trim().split('\n').find((line) => line.includes(`slack:${fn}`))?.split(' ')[0];
  assert.ok(id !== undefined, runs.out);
  const shown = await run(dir, 'runs', 'show', id, '--json');
  const value: unknown = JSON.parse(shown.out)?.run?.returned?.value;
  const texts: unknown = typeof value === 'object' && value !== null ? Reflect.get(value, 'texts') : undefined;
  assert.ok(Array.isArray(texts) && texts.every((t) => typeof t === 'string'), shown.out);
  return { texts };
}

const message = (n: number, user: string) => ({
  entity_type: 'message',
  id: `m${n}`,
  data: { channel: 'C0BUSY', ts: `${1700000000 + n}.000100`, user, text: `message ${n}` },
});

test('Slack as a component: a walk of 1,001 messages answers every one', { timeout: 8 * 60_000 }, async () => {
  const world = await slackWorld(program('count_all', 'channel-[m:Messages]->'));
  try {
    await seedSlack(world.channels, [
      { entity_type: 'channel', id: 'C0BUSY', data: { id: 'C0BUSY', name: 'busy', is_private: false, is_member: true } },
      ...Array.from({ length: 1001 }, (_, n) => message(n, 'U2')),
    ]);
    const all = await run(world.dir, 'run', 'count_all');
    assert.equal(all.code, 0, all.out);
    const { texts } = await returned(world.dir, 'count_all');
    assert.equal(new Set(texts).size, 1001);
  } finally {
    await world.close();
  }
});

test('Slack as a component: a LIMIT with a WHERE Slack cannot apply, on a channel past history_pages, reads only the pages it needs', { timeout: 8 * 60_000 }, async () => {
  const world = await slackWorld(program('first_by', 'channel-[m:Messages WHERE m.User == "U1" LIMIT 3]->'), { history_pages: '5' });
  try {
    // 6,000 messages, newest first; the three newest by U1 sit on the second page of 200.
    await seedSlack(world.channels, [
      { entity_type: 'channel', id: 'C0BUSY', data: { id: 'C0BUSY', name: 'busy', is_private: false, is_member: true } },
      ...Array.from({ length: 6000 }, (_, n) => message(n, n >= 5600 && n < 5700 && n % 10 === 0 ? 'U1' : 'U2')),
    ]);
    await forgetSlackCalls(world.channels);
    const limited = await run(world.dir, 'run', 'first_by');
    assert.equal(limited.code, 0, limited.out);
    assert.deepEqual((await returned(world.dir, 'first_by')).texts, ['message 5690', 'message 5680', 'message 5670']);
    assert.ok((await slackCalls(world.channels)).filter((method) => method === 'conversations.history').length <= 3, 'the walk stopped at the page that held its matches');
  } finally {
    await world.close();
  }
});
