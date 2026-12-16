// Once Slack has said it does not accept a bot token, the same token is not
// sent again for a little while, whichever call asks: the answer would be the
// same, and the next call (a run reads several things, and a type's
// description lists the channels beside the read) would only be refused again.
// A different token is a different connection and is sent. After the time, the
// token is sent again, in case it was put right.

import { createSlackClient } from '../api_client';

const refusing = (code: string): typeof fetch => async () => Response.json({ ok: false, error: code });

describe('a bot token Slack refused', () => {
  it('is not sent again by the next call, whichever method it is, until the time is up', async () => {
    let now = 20_000_000;
    let sent = 0;
    const hostFetch: typeof fetch = async (...args) => {
      sent += 1;
      return refusing('invalid_auth')(...args);
    };
    const client = createSlackClient({ token: 'xoxb-refused-1', fetch: hostFetch, retry: { now: () => now } });
    await expect(client.api.conversations.list({})).rejects.toMatchObject({ data: { error: 'invalid_auth' } });
    await expect(client.api.users.list({})).rejects.toMatchObject({ data: { error: 'invalid_auth' }, message: expect.stringContaining('@lf/slack') });
    await expect(client.lookups.auth.test()).rejects.toMatchObject({ data: { error: 'invalid_auth' } });
    await expect(client.api.chat.postMessage({ channel: 'C1', text: 'hi' })).rejects.toMatchObject({ data: { error: 'invalid_auth' }, writeOutcome: 'not_applied' });
    expect(sent).toBe(1);
    now += 31_000;
    await expect(client.api.users.list({})).rejects.toMatchObject({ data: { error: 'invalid_auth' } });
    expect(sent).toBe(2);
  });

  it('does not stop another token', async () => {
    let sent = 0;
    const hostFetch: typeof fetch = async () => {
      sent += 1;
      return Response.json({ ok: false, error: 'token_revoked' });
    };
    await createSlackClient({ token: 'xoxb-refused-2', fetch: hostFetch }).api.auth.test().catch(() => undefined);
    await createSlackClient({ token: 'xoxb-refused-3', fetch: hostFetch }).api.auth.test().catch(() => undefined);
    expect(sent).toBe(2);
  });

  it('is remembered for a 401 too', async () => {
    let sent = 0;
    const hostFetch: typeof fetch = async () => {
      sent += 1;
      return new Response('', { status: 401 });
    };
    const client = createSlackClient({ token: 'xoxb-refused-4', fetch: hostFetch });
    await client.api.auth.test().catch(() => undefined);
    await expect(client.api.users.list({})).rejects.toMatchObject({ statusCode: 401 });
    expect(sent).toBe(1);
  });

  it('is not remembered for any other refusal', async () => {
    let sent = 0;
    const hostFetch: typeof fetch = async () => {
      sent += 1;
      return Response.json({ ok: false, error: 'channel_not_found' });
    };
    const client = createSlackClient({ token: 'xoxb-refused-5', fetch: hostFetch });
    await client.api.conversations.info({ channel: 'C9' }).catch(() => undefined);
    await client.api.conversations.history({ channel: 'C9' }).catch(() => undefined);
    expect(sent).toBe(2);
  });
});
