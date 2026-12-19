// The module over a host context: which bot a credential reaches, where it
// reaches it, how a message is sent to a chat, and how an owned file
// names its install. The whole surface's answers are held to the legacy
// adapter by lf-platform's apps/api recorded parity (telegram_parity.unit.test.ts).

import { LANGUAGE_VERSION, checkSourceInRust, type CatalogSnapshot } from 'movement-lang';
import type { Arrival, FileRef } from 'engine-contracts';
import type { CredentialFields, ModuleCredential } from 'module-kit';

import { loadedModule, moduleManifest, noCredential, refusingKv } from 'module-kit';
import { lentContext } from 'module-kit/in_process';
import { instanceSchemaFromDescriptors, makeMetaPosition, makeStablePosition, makeUnstablePosition, positionData } from 'movement-engine/public/catalog';

import { telegramModule } from '../index';

const silent = { debug: () => {}, info: () => {}, warn: () => {}, error: () => {} };

function credential(fields: CredentialFields): ModuleCredential {
  return { name: 'telegram', fields: async () => fields, update: async () => {} };
}

const lentNothing = { put: async (): Promise<FileRef> => ({ __brand: 'FileRef' }), read: async function* () {} };

/** The manifest the host reads from the module: what the kit builds from the definition and what `create` returned. */
function wireManifest(fields: CredentialFields) {
  return moduleManifest(loadedModule(telegramModule, lentContext({
    tenant: 'team-1',
    credential: credential(fields),
    log: silent,
    files: lentNothing,
    kv: refusingKv('no kv'),
    validateResults: true,
  })));
}

function load(input: { credential: ModuleCredential; baseUrlOverride?: string; credentialRef?: string }) {
  const calls: string[] = [];
  const bodies: unknown[] = [];
  const fetch: typeof globalThis.fetch = async (url, init) => {
    calls.push(String(url));
    bodies.push(typeof init?.body === 'string' ? JSON.parse(init.body) : undefined);
    return new Response(JSON.stringify({ ok: true, result: { message_id: 9, chat: { id: 777 } } }), { status: 200 });
  };
  const adapter = telegramModule.create(lentContext({
    tenant: 'team-1',
    credential: input.credential,
    fetch,
    log: silent,
    files: lentNothing,
    kv: refusingKv('no kv'),
    ...(input.baseUrlOverride !== undefined ? { baseUrlOverride: input.baseUrlOverride } : {}),
    ...(input.credentialRef !== undefined ? { credentialRef: input.credentialRef } : {}),
    validateResults: true,
  }));
  return { adapter, calls, bodies };
}

/** The arrivals a delivery reports, and the events it does not. */
async function delivered(adapter: ReturnType<typeof load>['adapter'], raw: unknown): Promise<{ events: unknown[]; arrivals: Arrival[] }> {
  const inbound = await adapter.preprocessInbound?.({ raw });
  return { events: inbound?.events ?? [], arrivals: inbound?.arrivals ?? [] };
}

/** The arrival's landing, for one that landed. */
function landing(arrival: Arrival | undefined) {
  if (arrival === undefined || 'gone' in arrival) throw new Error('no arrival landed');
  return arrival;
}

/** A delivery of a message `from` sent. */
function messageFrom(from: { id: number; username?: string }) {
  return { update_id: 1, message: { message_id: 5, date: 1, chat: { id: from.id, type: 'private' }, from, text: 'hey' } };
}

const mutationContext = { source: {}, occurredAt: '2026-10-17T00:00:00.000Z' };

/** A write on the connection's own `Messages` edge: no parent record. */
const dm = (adapter: ReturnType<typeof load>['adapter'], fields: Record<string, unknown> = { Text: 'hi', 'Chat Id': '777' }) =>
  adapter.createRecord({ mutationContext, recordType: 'Message', fields } as never);

const reply = (adapter: ReturnType<typeof load>['adapter'], fields: Record<string, unknown>) =>
  adapter.createRecord({
    mutationContext,
    recordType: 'Reply',
    fields,
    parentLinks: [{ recordType: 'Message', externalId: '5', edgeName: 'Replies', data: { chat_id: '777' } }],
  } as never);

describe('@lf/telegram', () => {
  it('declares its credential and its inbound, verified by the secret token a team bot is registered with', () => {
    const manifest = wireManifest({ botToken: 'T' });
    expect(manifest.adapterType).toBe('telegram');
    expect(manifest.credentials?.[0]?.name).toBe('telegram');
    expect(manifest.inbound).toEqual({ providerKey: 'telegram', scheme: 'telegram_secret_token', signatureHeaders: ['x-telegram-bot-api-secret-token'] });
  });

  it('sends with the credential’s bot token at its base URL', async () => {
    const { adapter, calls } = load({ credential: credential({ botToken: 'T1', baseUrl: 'http://bots.test/' }) });
    await expect(dm(adapter)).resolves.toMatchObject({ externalId: '9', data: { chat_id: '777' } });
    expect(calls).toEqual(['http://bots.test/botT1/sendMessage']);
  });

  it('the host’s base URL override wins over the credential’s', async () => {
    const { adapter, calls } = load({ credential: credential({ botToken: 'T1', baseUrl: 'http://bots.test' }), baseUrlOverride: 'http://fake.test/telegram' });
    await dm(adapter);
    expect(calls).toEqual(['http://fake.test/telegram/botT1/sendMessage']);
  });

  it.each([
    ['a blank token', credential({ botToken: '  ' })],
    ['no token', credential({})],
    ['an unreadable credential', noCredential('nothing connected')],
  ])('with %s, reads still answer and a send refuses by name', async (_name, given) => {
    const { adapter, calls } = load({ credential: given });
    await expect(adapter.listEntryPoints()).resolves.toHaveLength(3);
    await expect(dm(adapter)).rejects.toThrow(/no usable Telegram bot token for this install/);
    expect(calls).toEqual([]);
  });

  it('a message to a chat id goes to that chat, and a reply goes to its message’s chat, threaded', async () => {
    const { adapter, bodies } = load({ credential: credential({ botToken: 'T' }) });
    await expect(dm(adapter, { Text: 'hi', 'Chat Id': ' 777 ' })).resolves.toMatchObject({ externalId: '9', data: { chat_id: '777' } });
    await expect(reply(adapter, { Text: 'yes' })).resolves.toMatchObject({ data: { chat_id: '777' } });
    expect(bodies).toEqual([
      { chat_id: '777', text: 'hi' },
      { chat_id: '777', text: 'yes', reply_to_message_id: 5 },
    ]);
  });

  it('says a new message must name its chat and a reply may not, so the checker can refuse both before a run', async () => {
    const { adapter } = load({ credential: credential({ botToken: 'T' }) });
    const chat = (type: Awaited<ReturnType<typeof adapter.describe>>) => type?.fields.find((f) => f.displayName === 'Chat Id');
    expect(chat(await adapter.describe('Message'))).toMatchObject({ writable: true, required: true });
    expect(chat(await adapter.describe('Reply'))).toMatchObject({ writable: false });
    const message = await adapter.describe('Message');
    expect(message?.references.find((r) => r.name === 'Replies')?.targetTypeId).toBe('telegram:reply');
    const reply = await adapter.describe('Reply');
    expect(reply?.references.map((r) => r.name)).toEqual(['Replies']);
    expect(reply?.fields.filter((f) => f.writable).map((f) => f.displayName)).toEqual(['Text', 'Reply Markup']);
  });

  it('a reply to a reply goes to the same chat, threaded under it', async () => {
    const { adapter, calls } = load({ credential: credential({ botToken: 'T' }) });
    await adapter.createRecord({
      mutationContext,
      recordType: 'Reply',
      fields: { Text: 'again' },
      parentLinks: [{ recordType: 'Reply', externalId: '9', edgeName: 'Replies', data: { chat_id: '777' } }],
    } as never);
    expect(calls).toHaveLength(1);
  });

  it('a direct message with no chat id is refused, and so is a reply that names one, before anything is sent', async () => {
    const { adapter, calls } = load({ credential: credential({ botToken: 'T' }) });
    await expect(dm(adapter, { Text: 'hi' })).rejects.toThrow(/sent from the root needs a `Chat Id`/);
    await expect(dm(adapter, { Text: 'hi', 'Chat Id': '  ' })).rejects.toThrow(/sent from the root needs a `Chat Id`/);
    await expect(reply(adapter, { Text: 'yes', 'Chat Id': '888' })).rejects.toThrow(/must not name a `Chat Id`/);
    expect(calls).toEqual([]);
  });

  it('knows no linked people: no Linked User type, no Sender hop, no Sender Email, and an arrival carries no address', async () => {
    const { adapter } = load({ credential: credential({ botToken: 'T' }) });
    const entries = await adapter.listEntryPoints();
    expect(entries.map((e) => e.typeId)).toEqual(['telegram:message', 'telegram:reply', 'telegram:attachment']);
    await expect(adapter.describe('Linked User')).resolves.toBeNull();
    const message = await adapter.describe('Message');
    expect(message?.fields.map((f) => f.displayName)).not.toContain('Sender Email');
    expect(message?.references.map((r) => r.name)).toEqual(['Attachments', 'Replies']);
    const root = await adapter.edgesFrom?.(makeMetaPosition('telegram'));
    expect(root?.descriptor.references.map((r) => r.name)).toEqual(['Messages']);
    const arrived = landing((await delivered(adapter, messageFrom({ id: 777, username: 'adas' }))).arrivals[0]);
    expect(arrived.landing.fields).toMatchObject({ 'Sender Id': '777', 'Sender Username': 'adas' });
    expect(Object.keys(arrived.landing.fields)).not.toContain('Sender Email');
    expect(Object.keys(arrived.landing.fields)).not.toContain('sender_email');
    expect(arrived.landing).not.toHaveProperty('unknown');
    expect(arrived).not.toHaveProperty('actor');
  });

  it('declares no actor identity methods', () => {
    const { methods } = wireManifest({ botToken: 'T' });
    expect(methods).not.toContain('getActorCandidates');
    expect(methods).not.toContain('extractActor');
    expect(methods).toContain('resolveFileRef');
  });

  it('an attachment’s file names the install the host gave', async () => {
    const attachment = makeUnstablePosition({ adapterType: 'telegram', recordType: 'Attachment', data: { file_id: 'F1', name: 'a.pdf' } });
    const named = load({ credential: credential({ botToken: 'T' }), credentialRef: 'cred-1' });
    await expect(named.adapter.getFieldValue({ position: attachment, fieldId: 'File' })).resolves.toMatchObject({
      source: { adapterType: 'telegram', credentialId: 'cred-1', handle: 'F1' },
    });
    const unnamed = load({ credential: credential({ botToken: 'T' }) });
    await expect(unnamed.adapter.getFieldValue({ position: attachment, fieldId: 'File' })).resolves.toEqual({
      __brand: 'FileRef',
      name: 'a.pdf',
      source: { adapterType: 'telegram', handle: 'F1' },
    });
  });

  it('lists Messages as a listenable root edge landing on the message, pushed to the connection', async () => {
    const { adapter } = load({ credential: credential({}) });
    const entries = await adapter.listEntryPoints();
    expect(entries.find((e) => e.typeId === 'telegram:message')).toEqual({
      typeId: 'telegram:message',
      displayName: 'Message',
      collectionName: 'Messages',
      writable: true,
      readable: false,
      listenable: true,
      delivery: 'connection',
      identity: 'Id',
    });
    const root = await adapter.edgesFrom?.(makeMetaPosition('telegram'));
    expect(root?.descriptor.references.find((r) => r.name === 'Messages')).toMatchObject({ listenable: true, readable: false, targetTypeId: 'telegram:message' });
    expect((await adapter.describe('Message'))?.fields.map((f) => f.displayName)).toContain('Id');
  });

  it('declares no event vocabulary of the 0.12 form, and states protocol 2.6', () => {
    const manifest = wireManifest({});
    expect(manifest).not.toHaveProperty('subscribableEvents');
    expect(manifest).not.toHaveProperty('defaultSubscribedEvents');
    expect(manifest.methods).not.toContain('listEventTypes');
    expect(telegramModule.protocolMinor).toBe(6);
  });

  it('a delivery reports its message as one arrival on Messages, named by chat and message; anything else none', async () => {
    const { adapter } = load({ credential: credential({}) });
    const raw = { update_id: 1, message: { message_id: 5, date: 1_760_000_000, chat: { id: 7, type: 'private' }, from: { id: 7, username: 'ada' }, text: 'hey' } };
    const { events, arrivals } = await delivered(adapter, raw);
    expect(events).toEqual([]);
    expect(arrivals).toEqual([
      {
        edge: 'Messages',
        identity: '7:5',
        landing: {
          recordId: '5',
          recordType: 'Message',
          fields: expect.objectContaining({
            Id: '7:5',
            'Message Id': '5',
            Text: 'hey',
            'Chat Id': '7',
            'Chat Type': 'private',
            'Sender Id': '7',
            'Sender Username': 'ada',
            Date: '2025-10-09T08:53:20.000Z',
            // What a read finds it under.
            text: 'hey',
            chat_id: '7',
            message_id: '5',
          }),
        },
        occurredAt: '2025-10-09T08:53:20.000Z',
      },
    ]);
    // No key: the root edge names no record it hangs off.
    expect(arrivals[0]).not.toHaveProperty('key');
    for (const raw of [{ callback_query: { id: 'x' } }, { update_id: 2, edited_message: { message_id: 5, chat: { id: 7 } } }, 'nonsense']) {
      await expect(delivered(adapter, raw)).resolves.toEqual({ events: [], arrivals: [] });
    }
  });

  it('numbers within a chat are told apart: the same message id in another chat is another arrival', async () => {
    const { adapter } = load({ credential: credential({}) });
    const delivery = (chat: number) => ({ update_id: chat, message: { message_id: 5, date: 1, chat: { id: chat, type: 'private' }, from: { id: chat }, text: 'x' } });
    const identities = await Promise.all([7, 8, 7].map(async (chat) => landing((await delivered(adapter, delivery(chat))).arrivals[0]).identity));
    expect(identities).toEqual(['7:5', '8:5', '7:5']);
  });

  it('a message that arrived is read by its display names', async () => {
    const { adapter } = load({ credential: credential({ botToken: 'T' }) });
    const raw = { update_id: 1, message: { message_id: 5, date: 1, chat: { id: 777, type: 'private' }, from: { id: 777, username: 'adas' }, text: 'hey' } };
    const arrived = landing((await delivered(adapter, raw)).arrivals[0]).landing;
    const message = makeStablePosition({ adapterType: 'telegram', recordType: 'Message', recordId: arrived.recordId ?? '', data: arrived.fields });
    await expect(adapter.getFieldValue({ position: message, fieldId: 'Text' })).resolves.toBe('hey');
    await expect(adapter.getFieldValue({ position: message, fieldId: 'Chat Id' })).resolves.toBe('777');
    expect(positionData(message)).toMatchObject({ sender_id: '777' });
  });

  it('the checker takes a listen on Messages narrowed by Chat Id, and refuses a field the message lacks', async () => {
    const { adapter } = load({ credential: credential({}) });
    const entries = await adapter.listEntryPoints();
    const descriptors = new Map(
      (await Promise.all(entries.map(async (e) => [e.typeId, await adapter.describe(e.typeId)] as const))).flatMap(([typeId, d]) => (d ? [[typeId, d] as const] : [])),
    );
    const { schema } = instanceSchemaFromDescriptors({ adapterType: 'telegram', entries, descriptors, supportsInPlaceUpdate: true });
    const snapshot: CatalogSnapshot = {
      adapters: { telegram: { constructionArgs: [{ name: 'credentials', kind: 'credential', required: true }], canFire: true, schemas: { team_telegram: schema } } },
      credentials: { team_telegram: { adapters: ['telegram'] } },
      plugins: {},
    };
    const program = (field: string) => `import { telegram } from adapters
import { team_telegram } from credentials

tg = connect telegram using team_telegram

function got(m: <tg-[:Messages]->>) {
  write m-[:Replies]-> { Text: "got it" }
}

listen to tg-[m:Messages WHERE m.\`${field}\` == "42"]-> fire got
`;
    const errors = (source: string) =>
      checkSourceInRust(source, snapshot, { languageVersion: LANGUAGE_VERSION })
        .filter((d) => (d.severity ?? 'error') === 'error')
        .map((d) => `${d.code} ${d.message}`);
    expect(errors(program('Chat Id'))).toEqual([]);
    expect(errors(program('Chat')).join('\n')).toMatch(/Chat/);
  });

  it('a 0.12 listen with no settings becomes a listen on Messages, its parameter typed by the edge', () => {
    expect(wireManifest({}).listenSettingsBecome).toEqual({ path: ['Messages'], aliases: ['m'], paramFrom: 'Message', keys: {} });
  });
});
