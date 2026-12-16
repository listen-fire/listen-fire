// A field a run reads from Slack (a message's `Mentions App`, a member's
// address) is read through the client that asks again after a failure, so one
// server error does not turn the value into "unknown". The bounded client is
// for a delivery, which must answer Slack within seconds.

import type { CredentialFields, ModuleCredential } from 'module-kit/define';
import { refusingKv } from 'module-kit/in_process';
import { makeUnstablePosition } from 'movement-engine/public/catalog';

import { slackModule } from '../index';
import { loadedSlack, refusingStreams } from './loaded';

const silent = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

const credential = (fields: CredentialFields): ModuleCredential => ({
  name: 'slack',
  fields: async () => fields,
  update: async () => {},
});

/** A Slack whose every method answers a server error the first time it is asked, and its answer after. */
function flaky(): { fetch: typeof fetch; asked: string[] } {
  const asked: string[] = [];
  const failed = new Set<string>();
  const hostFetch: typeof fetch = async (input) => {
    const method = String(input).split('/').pop() ?? '';
    asked.push(method);
    if (!failed.has(method)) {
      failed.add(method);
      return new Response('down', { status: 503 });
    }
    if (method === 'auth.test') return Response.json({ ok: true, user_id: 'UBOT', bot_id: 'B1' });
    if (method === 'users.info') return Response.json({ ok: true, user: { id: 'U1', profile: { email: 'Ada@Example.com' } } });
    return Response.json({ ok: true });
  };
  return { fetch: hostFetch, asked };
}

function load(hostFetch: typeof fetch) {
  return loadedSlack(slackModule, {
    tenant: 'team-1',
    credential: credential({ accessToken: 'xoxb-run-fields', baseUrl: 'http://slack.test/api/' }),
    fetch: hostFetch,
    log: silent,
    files: refusingStreams('no files'),
    kv: refusingKv('no kv'),
    validateResults: true,
  });
}

describe('a field a run reads from Slack', () => {
  it('a message\'s Mentions App is known after one server error, not unknown', async () => {
    const slack = flaky();
    const { adapter } = load(slack.fetch);
    const message = makeUnstablePosition({ adapterType: 'slack', recordType: 'Message', data: { channel: 'C1', ts: '1700000000.000100', text: 'hi <@UBOT>', user: 'U2' } });
    await expect(adapter.getFieldValue({ position: message, fieldId: 'Mentions App' })).resolves.toBe(true);
    expect(slack.asked).toEqual(['auth.test', 'auth.test']);
  });

  it('a member\'s address is read after one server error', async () => {
    const slack = flaky();
    const { adapter } = load(slack.fetch);
    const press = makeUnstablePosition({ adapterType: 'slack', recordType: 'Interaction', data: { id: 'trig-1', at: null, actions: [], user: { id: 'U1' } } });
    await expect(adapter.getFieldValue({ position: press, fieldId: 'Pressed By Email' })).resolves.toBe('ada@example.com');
    expect(slack.asked).toEqual(['users.info', 'users.info']);
  });
});
