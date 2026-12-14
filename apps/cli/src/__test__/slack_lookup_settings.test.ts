// `@lf/slack`'s lookup settings, end to end: `listen-fire connect --setting
// lookup_timeout_ms=...` reaches the module on a served delivery. The fake
// Slack receives `conversations.info` and never answers it; a listen that
// filters on the channel's name makes that lookup, so how long the delivery
// waits is how long the lookup was allowed.

import assert from 'node:assert/strict';
import { test } from 'node:test';

import { served } from './example';
import { HEADER, deliver, eventCallback, seedSlack, slackWorld } from './slack_world';

const PROGRAM = `${HEADER}
function heard(m: <chat-[:Message]->>) {
  return "heard \${m.Message}"
}

listen to chat-[ch:Channels WHERE ch.Name IN ["deals"]]->-[:Messages]-> fire heard
`;

/** How long a delivery that needs the channel's name waits while Slack does not answer it. */
async function deliveryTimeWhileSlackStandsStill(settings: Record<string, string>): Promise<number> {
  const world = await slackWorld(PROGRAM, settings);
  try {
    await seedSlack(world.channels, [{ entity_type: 'channel', id: 'C0DEALS', data: { id: 'C0DEALS', name: 'deals', is_private: false, is_member: true } }]);
    await fetch(`${world.channels.url}/slack/control/stall`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ methods: ['conversations.info'] }) });
    const serving = await served(world.dir);
    try {
      const ts = (Date.now() / 1000).toFixed(6);
      const started = Date.now();
      const delivered = await deliver(serving, eventCallback({ type: 'message', channel: 'C0DEALS', user: 'U001', text: 'Acme', ts }), 'application/json');
      const took = Date.now() - started;
      assert.ok(delivered.status >= 200 && delivered.status < 300, delivered.body);
      return took;
    } finally {
      await serving.stop();
    }
  } finally {
    await world.close();
  }
}

test('lookup_timeout_ms set at connect bounds a delivery\'s lookup, not the 2 s default', async () => {
  const took = await deliveryTimeWhileSlackStandsStill({ lookup_timeout_ms: '300' });
  assert.ok(took >= 250, `the lookup gave up after only ${took}ms`);
  assert.ok(took < 1500, `the lookup waited ${took}ms: the setting did not reach it`);
});
