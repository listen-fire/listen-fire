// What a failed send or draft says of whether it was applied, and what a
// request that carries the token does and says. A 4xx is Google refusing: not
// applied. Anything else (a 5xx, a redirect, an answer that cannot be read)
// may have been applied, and a send that may have gone out is not repeated.

import { CredentialRefusedError } from 'module-kit/adapter_protocol';

import { GmailApiClient } from '../api_client';
import { sendGmailMessage, draftGmailMessage } from '../write';
import { silentLog } from './host';

type Answer = () => Response;

const json = (status: number, payload: unknown): Answer => () => new Response(JSON.stringify(payload), { status, headers: { 'content-type': 'application/json' } });
const refused = (status: number, message = `scripted ${status}`) => json(status, { error: { code: status, message } });
const sentOk = () => json(200, { id: 'sent-1', threadId: 't-1', labelIds: ['SENT'] });

const SEND = 'https://www.googleapis.com/auth/gmail.send';
const COMPOSE = 'https://www.googleapis.com/auth/gmail.compose';
const TOKEN = 'ya29.secret-token-value';

function clientOver(answers: Array<Answer | Error>) {
  const inits: RequestInit[] = [];
  let at = 0;
  const fetchFake: typeof fetch = async (_input, init) => {
    inits.push(init ?? {});
    const next = answers[Math.min(at++, answers.length - 1)];
    if (next instanceof Error) throw next;
    return next();
  };
  const client = new GmailApiClient(
    { mailbox: 'me@example.com', method: 'oauth', grantedScopes: [SEND, COMPOSE] },
    { accessToken: async () => TOKEN, fetch: fetchFake, baseUrl: 'https://gmail.test', retry: { sleep: async () => undefined, random: () => 1 } },
  );
  return { client, inits };
}

const outbound = (client: GmailApiClient) => ({
  client,
  log: silentLog,
  readFile: async () => new Uint8Array(),
  maxAttachedBytes: 1000,
  fields: { to: ['you@example.com'], subject: 'Hi', body: 'Hello' },
});

describe('a refused write is not applied', () => {
  it.each([400, 403, 404])('a %i on a send', async (status) => {
    const { client } = clientOver([refused(status)]);
    await expect(sendGmailMessage(outbound(client))).rejects.toMatchObject({ writeOutcome: 'not_applied' });
  });

  it('a 403 on a draft', async () => {
    const { client } = clientOver([refused(403)]);
    await expect(draftGmailMessage(outbound(client))).rejects.toMatchObject({ writeOutcome: 'not_applied' });
  });

  it('a token the host could not give, before anything is sent', async () => {
    const { client, inits } = clientOver([sentOk()]);
    const noToken = new GmailApiClient(client.credentials, {
      accessToken: async () => {
        throw new Error('the host holds no token');
      },
      fetch: async () => {
        throw new Error('nothing should be sent');
      },
    });
    await expect(sendGmailMessage(outbound(noToken))).rejects.toMatchObject({ writeOutcome: 'not_applied' });
    expect(inits).toHaveLength(0);
  });
});

describe('a write that may have been applied says so', () => {
  it('a 408, which says nothing of whether Google acted', async () => {
    const { client } = clientOver([refused(408)]);
    await expect(sendGmailMessage(outbound(client))).rejects.toMatchObject({ writeOutcome: 'may_have_applied' });
  });

  it('a 200 whose body cannot be read', async () => {
    const { client } = clientOver([() => new Response('not json', { status: 200 })]);
    await expect(sendGmailMessage(outbound(client))).rejects.toMatchObject({ writeOutcome: 'may_have_applied' });
  });

  it('a 200 whose body is not what Gmail sends', async () => {
    const { client } = clientOver([json(200, { unexpected: true })]);
    await expect(draftGmailMessage(outbound(client))).rejects.toMatchObject({ writeOutcome: 'may_have_applied' });
  });

  it('a redirect, which is not followed', async () => {
    const { client } = clientOver([() => new Response(null, { status: 302, headers: { location: 'https://elsewhere.example/' } })]);
    await expect(sendGmailMessage(outbound(client))).rejects.toMatchObject({ writeOutcome: 'may_have_applied' });
  });
});

describe('a 401 is the host\'s to answer', () => {
  it('a read, a send and a draft each ask the host to refresh the credential, naming it and not the token', async () => {
    const { client } = clientOver([refused(401, `Invalid Credentials ${TOKEN}`)]);
    for (const call of [() => client.getProfile(), () => client.sendMessage({ raw: 'AAAA' }), () => client.createDraft({ raw: 'AAAA' })]) {
      const failed = await call().catch((error: unknown) => error);
      expect(failed).toBeInstanceOf(CredentialRefusedError);
      expect(String(failed)).toContain('@lf/gmail');
      expect(String(failed)).not.toContain(TOKEN);
    }
  });
});

describe('the token', () => {
  it('rides a request that does not follow a redirect, read or write', async () => {
    const { client, inits } = clientOver([json(200, { emailAddress: 'me@example.com', historyId: '1' }), sentOk()]);
    await client.getProfile();
    await client.sendMessage({ raw: 'AAAA' });
    expect(inits.map((init) => init.redirect)).toEqual(['manual', 'manual']);
  });

  it('is in no error text, though Google or the connection repeats it', async () => {
    const echoed = clientOver([refused(401, `Invalid Credentials: ${TOKEN}`)]).client;
    const read = await echoed.getProfile().catch((error: unknown) => error);
    expect(String(read)).not.toContain(TOKEN);
    const lost = clientOver([new TypeError(`fetch failed for Authorization: Bearer ${TOKEN}`)]).client;
    const sent = await lost.sendMessage({ raw: 'AAAA' }).catch((error: unknown) => error);
    expect(String(sent)).not.toContain(TOKEN);
    expect(sent instanceof Error ? String(sent.cause) : '').not.toContain(TOKEN);
  });
});
