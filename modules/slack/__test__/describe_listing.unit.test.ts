// A channel type's description offers the workspace's channel names as the
// values of its Name field. That is a hint added to a description the engine
// asks for often, so a Slack that is failing must not be asked again and again
// for it: one sequence of attempts is made, its failure is kept for a few
// seconds, and the description comes without the hint.

import { refusingKv } from 'module-kit/in_process';

import { slackModule } from '../index';
import { loadedSlack, refusingStreams } from './loaded';
import { SLACK_CHANNEL_TYPE_ID } from '../read_graph';

const silent = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

describe('the channel type\'s description when Slack is failing', () => {
  it('asks Slack for its channels in one sequence of attempts, not in one per description', async () => {
    const listed: string[] = [];
    const hostFetch: typeof fetch = async (input) => {
      listed.push(String(input).split('/').pop() ?? '');
      return new Response('down', { status: 500 });
    };
    const { adapter } = loadedSlack(slackModule, {
      tenant: 't',
      credential: { name: 'slack', fields: async () => ({ accessToken: 'xoxb-describe', baseUrl: 'http://slack.test/api/' }), update: async () => {} },
      fetch: hostFetch,
      log: silent,
      files: refusingStreams('no files'),
      kv: refusingKv('no kv'),
    });
    for (let described = 0; described < 3; described++) {
      const descriptor = await adapter.describe(SLACK_CHANNEL_TYPE_ID);
      expect(descriptor?.fields.find((field) => field.fieldId === 'name')?.description).toContain('Channel listing unavailable');
    }
    // The client's four attempts of one request; the second and third description ask nothing.
    expect(listed.filter((method) => method === 'conversations.list')).toHaveLength(4);
  });
});

describe('the message type\'s text field', () => {
  it('the message\'s text field offers no function', async () => {
    const { adapter } = loadedSlack(slackModule, {
      tenant: 't',
      credential: { name: 'slack', fields: async () => ({ accessToken: 'xoxb-describe', baseUrl: 'http://slack.test/api/' }), update: async () => {} },
      fetch: async () => new Response('down', { status: 500 }),
      log: silent,
      files: refusingStreams('no files'),
      kv: refusingKv('no kv'),
    });
    const descriptor = await adapter.describe('slack:message');
    const text = descriptor?.fields.find((field) => field.fieldId === 'text');
    expect(text).toBeDefined();
    expect(text?.functions).toBeUndefined();
  });
});
