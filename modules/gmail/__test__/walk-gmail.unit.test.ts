// A walk of `Messages`: the mailbox's search reads a label by its name, and
// the message it hands back names its labels the same way, so the engine's
// own check of `List.includes(m.Labels, "Deals")` over what came back agrees.

import type { Expression } from 'engine-contracts/expression/expression';
import { makeMetaPosition } from 'movement-engine/public/catalog';

import type { GmailApiClient, GmailMessage } from '../api_client';
import { adapterOver } from './host';

const LABELS = [
  { id: 'INBOX', name: 'INBOX' },
  { id: 'Label_deals', name: 'Deals' },
  { id: 'Label_other', name: 'Other' },
];

function wire(id: string, labelIds: string[]): GmailMessage {
  return {
    id,
    threadId: `t-${id}`,
    labelIds,
    snippet: id,
    internalDate: String(Date.UTC(2026, 8, 22, 9, 30)),
    payload: { mimeType: 'text/plain', filename: '', headers: [{ name: 'Subject', value: `About ${id}` }], body: { size: 1, data: Buffer.from('hi').toString('base64url') } },
  };
}

/** A mailbox whose search takes `label:<name>` the way Gmail does. */
function mailbox(messages: GmailMessage[]) {
  const searched: (string | undefined)[] = [];
  const client = {
    credentials: { mailbox: 'nemo@example.com', method: 'oauth' },
    async listLabels() {
      return LABELS;
    },
    async listMessages(input: { query?: string }) {
      searched.push(input.query);
      const wanted = /^label:(\S+)$/.exec(input.query ?? '')?.[1];
      const id = LABELS.find((label) => label.name === wanted)?.id;
      return { messages: messages.filter((m) => id === undefined || m.labelIds?.includes(id)).map((m) => ({ id: m.id })) };
    },
    async getMessage(id: string) {
      const found = messages.find((m) => m.id === id);
      if (found === undefined) throw new Error(`no message ${id}`);
      return found;
    },
  } as unknown as GmailApiClient;
  return { client, searched };
}

const labelsContain = (name: string): Expression =>
  ({ type: 'compare', op: 'contains', left: { type: 'edge_property', propertyTypeId: 'Labels' }, right: { type: 'static', value: name } }) as Expression;

describe('a walk of Messages names labels the way its search and the program do', () => {
  const messages = [wire('deal', ['INBOX', 'Label_deals']), wire('plain', ['INBOX']), wire('other', ['Label_other'])];

  it('filtering by a user label name returns its messages, reading Labels gives names', async () => {
    const { client, searched } = mailbox(messages);
    const adapter = adapterOver(client);
    const found = await adapter.getRelated({ position: makeMetaPosition('gmail'), fieldId: 'Messages', direction: 'outgoing', where: labelsContain('Deals') });

    expect(searched).toEqual(['label:Deals']);
    expect(await Promise.all(found.map((r) => adapter.getFieldValue({ position: r.position, fieldId: 'Subject' })))).toEqual(['About deal']);
    expect(await adapter.getFieldValue({ position: found[0]!.position, fieldId: 'Labels' })).toEqual(['INBOX', 'Deals']);
  });

  it('keeps a system label as Gmail names it and asks for the label list only when a user label is there', async () => {
    const { client } = mailbox([wire('plain', ['INBOX', 'UNREAD'])]);
    const listed = jest.spyOn(client, 'listLabels');
    const adapter = adapterOver(client);
    const found = await adapter.getRelated({ position: makeMetaPosition('gmail'), fieldId: 'Messages', direction: 'outgoing' });

    expect(await Promise.all(found.map((r) => adapter.getFieldValue({ position: r.position, fieldId: 'Labels' })))).toEqual([['INBOX', 'UNREAD']]);
    expect(listed).not.toHaveBeenCalled();
  });

  it('reads one message back by id with its labels by name', async () => {
    const { client } = mailbox(messages);
    const record = await adapterOver(client).readRecord({ recordType: 'Message', externalId: 'deal' } as never);
    expect(record?.['labels']).toEqual(['INBOX', 'Deals']);
  });
});

// A walk filtered by address: the search Gmail receives carries the lower case
// address, and the records that come back hold the bare address of a recipient
// written with a name.
describe('a walk of Messages by address', () => {
  const withHeaders = (id: string, headers: { name: string; value: string }[]): GmailMessage => {
    const base = wire(id, ['INBOX']);
    return { ...base, payload: { ...base.payload!, headers: [{ name: 'Subject', value: `About ${id}` }, ...headers] } };
  };
  const messages = [
    withHeaders('rita', [{ name: 'From', value: '"Rita Okoye" <Rita@Acme.com>' }, { name: 'To', value: 'bob@x.com, "Al" <AL@y.com>' }]),
    withHeaders('other', [{ name: 'From', value: 'sam@z.com' }, { name: 'To', value: 'bob@x.com' }]),
  ];
  const cmp = (op: 'eq' | 'contains', name: string, value: string): Expression =>
    ({ type: 'compare', op, left: { type: 'edge_property', propertyTypeId: name }, right: { type: 'static', value } }) as Expression;

  /** A mailbox whose search answers `from:` / `to:` by the bare address, as Gmail does. */
  function addressed() {
    const searched: (string | undefined)[] = [];
    const client = {
      credentials: { mailbox: 'nemo@example.com', method: 'oauth' },
      async listLabels() {
        return LABELS;
      },
      async listMessages(input: { query?: string }) {
        searched.push(input.query);
        const [, operator, address] = /^(from|to):(\S+)$/.exec(input.query ?? '') ?? [];
        const hit = (m: GmailMessage) => (m.payload?.headers ?? []).some((h) => (h.name ?? '').toLowerCase() === operator && (h.value ?? '').toLowerCase().includes(address ?? ''));
        return { messages: messages.filter((m) => operator === undefined || hit(m)).map((m) => ({ id: m.id })) };
      },
      async getMessage(id: string) {
        return messages.find((m) => m.id === id)!;
      },
    } as unknown as GmailApiClient;
    return { client, searched };
  }

  it('sends to:<address> for List.includes(m.`To Addresses`, ...) and answers the recipient written with a name', async () => {
    const { client, searched } = addressed();
    const adapter = adapterOver(client);
    const found = await adapter.getRelated({ position: makeMetaPosition('gmail'), fieldId: 'Messages', direction: 'outgoing', where: cmp('contains', 'To Addresses', 'AL@y.com') });

    expect(searched).toEqual(['to:al@y.com']);
    expect(found).toHaveLength(1);
    expect(await adapter.getFieldValue({ position: found[0]!.position, fieldId: 'To Addresses' })).toEqual(['bob@x.com', 'al@y.com']);
    expect(await adapter.getFieldValue({ position: found[0]!.position, fieldId: 'Cc Addresses' })).toEqual([]);
  });

  it('sends from:<address> for m.`From Address` == ... and reads the sender back bare', async () => {
    const { client, searched } = addressed();
    const adapter = adapterOver(client);
    const found = await adapter.getRelated({ position: makeMetaPosition('gmail'), fieldId: 'Messages', direction: 'outgoing', where: cmp('eq', 'From Address', 'rita@acme.com') });

    expect(searched).toEqual(['from:rita@acme.com']);
    expect(found).toHaveLength(1);
    expect(await adapter.getFieldValue({ position: found[0]!.position, fieldId: 'From Address' })).toBe('rita@acme.com');
    expect(await adapter.getFieldValue({ position: found[0]!.position, fieldId: 'From' })).toBe('"Rita Okoye" <Rita@Acme.com>');
  });
});

// A LIMIT stops the search only when Gmail's search answers exactly what the
// engine's test keeps. `subject:Invoice` also finds "Invoice 12" and
// "RE: invoice", so the first n Gmail answers can hold fewer than n exact
// matches: the walk reads to its ceiling and the engine cuts.
describe('a walk of Messages with a LIMIT', () => {
  const subjected = (id: string, subject: string, labelIds: string[] = ['INBOX']): GmailMessage => {
    const base = wire(id, labelIds);
    return { ...base, payload: { ...base.payload!, headers: [{ name: 'Subject', value: subject }] } };
  };
  // Newest first, as Gmail answers: the two newest word matches are not exact.
  const messages = [
    subjected('n1', 'Invoice 12'),
    subjected('n2', 'RE: invoice', ['INBOX', 'Label_deals']),
    subjected('n3', 'Invoice', ['INBOX', 'Label_deals']),
    subjected('n4', 'Invoice 13'),
    subjected('n5', 'Invoice', ['INBOX', 'Label_deals']),
    subjected('n6', 'Invoice'),
  ];

  /** A mailbox whose search matches subject WORDS, ignoring case, reads a
   *  label by name, and stops at `maxResults`, as Gmail does. */
  function searching() {
    const asked: { query?: string; maxResults?: number }[] = [];
    let fetched = 0;
    const client = {
      credentials: { mailbox: 'nemo@example.com', method: 'oauth' },
      async listLabels() {
        return LABELS;
      },
      async listMessages(input: { query?: string; maxResults?: number }) {
        asked.push(input);
        const word = /^subject:(\S+)$/.exec(input.query ?? '')?.[1]?.toLowerCase();
        const labelName = /^label:(\S+)$/.exec(input.query ?? '')?.[1];
        const labelId = LABELS.find((label) => label.name === labelName)?.id;
        const hit = (m: GmailMessage): boolean => {
          if (word !== undefined) {
            const subject = m.payload?.headers?.find((h) => h.name === 'Subject')?.value ?? '';
            return subject.toLowerCase().split(/\W+/).includes(word);
          }
          return labelId === undefined || (m.labelIds ?? []).includes(labelId);
        };
        return { messages: messages.filter(hit).slice(0, input.maxResults).map((m) => ({ id: m.id })) };
      },
      async getMessage(id: string) {
        fetched += 1;
        return messages.find((m) => m.id === id)!;
      },
    } as unknown as GmailApiClient;
    return { client, asked, fetched: () => fetched };
  }

  const newestFirst = { fieldId: 'Date', direction: 'desc' as const };
  const subjectIs = (value: string): Expression =>
    ({ type: 'compare', op: 'eq', left: { type: 'edge_property', propertyTypeId: 'Subject' }, right: { type: 'static', value } }) as Expression;

  it('reads past the LIMIT when the search is a word search, so the exact newest two can be cut', async () => {
    const { client, asked } = searching();
    const adapter = adapterOver(client);
    const found = await adapter.getRelated({
      position: makeMetaPosition('gmail'), fieldId: 'Messages', direction: 'outgoing',
      where: subjectIs('Invoice'), orderBy: newestFirst, limit: 2,
    });
    const subjects = await Promise.all(found.map((r) => adapter.getFieldValue({ position: r.position, fieldId: 'Subject' })));
    const ids = await Promise.all(found.map((r) => adapter.getFieldValue({ position: r.position, fieldId: 'Message Id' })));

    expect(asked).toEqual([{ query: 'subject:Invoice', maxResults: 100 }]);
    expect(ids.filter((_, i) => subjects[i] === 'Invoice').slice(0, 2)).toEqual(['n3', 'n5']);
  });

  it('reads past the LIMIT when an exact test sits beside a loose one', async () => {
    const { client, asked } = searching();
    const where = { type: 'logical', op: 'and', operands: [labelsContain('Deals'), subjectIs('Invoice')] } as Expression;
    await adapterOver(client).getRelated({
      position: makeMetaPosition('gmail'), fieldId: 'Messages', direction: 'outgoing', where, orderBy: newestFirst, limit: 1,
    });
    expect(asked[0]?.maxResults).toBe(100);
  });

  it('reads past the LIMIT under an OR, which the search does not send', async () => {
    const { client, asked } = searching();
    const where = { type: 'logical', op: 'or', operands: [labelsContain('Deals'), labelsContain('Other')] } as Expression;
    await adapterOver(client).getRelated({
      position: makeMetaPosition('gmail'), fieldId: 'Messages', direction: 'outgoing', where, orderBy: newestFirst, limit: 1,
    });
    expect(asked[0]?.maxResults).toBe(100);
  });

  it('stops at the LIMIT when the WHERE names only a label, which Gmail answers exactly', async () => {
    const { client, asked, fetched } = searching();
    const found = await adapterOver(client).getRelated({
      position: makeMetaPosition('gmail'), fieldId: 'Messages', direction: 'outgoing',
      where: labelsContain('Deals'), orderBy: newestFirst, limit: 2,
    });
    expect(asked).toEqual([{ query: 'label:Deals', maxResults: 2 }]);
    expect(found).toHaveLength(2);
    expect(fetched()).toBe(2);
  });

  it('stops at the LIMIT with no WHERE', async () => {
    const { client, asked, fetched } = searching();
    await adapterOver(client).getRelated({
      position: makeMetaPosition('gmail'), fieldId: 'Messages', direction: 'outgoing', orderBy: newestFirst, limit: 3,
    });
    expect(asked).toEqual([{ maxResults: 3 }]);
    expect(fetched()).toBe(3);
  });
});

describe('a walk of a message\'s Attachments with a LIMIT', () => {
  const withAttachments: GmailMessage = {
    ...wire('m1', ['INBOX']),
    payload: {
      mimeType: 'multipart/mixed',
      filename: '',
      headers: [{ name: 'Subject', value: 'Two files' }],
      parts: [
        { mimeType: 'text/plain', filename: '', body: { size: 2, data: Buffer.from('hi').toString('base64url') } },
        { mimeType: 'application/pdf', filename: 'a.pdf', body: { attachmentId: 'att-a', size: 10 } },
        { mimeType: 'application/pdf', filename: 'b.pdf', body: { attachmentId: 'att-b', size: 20 } },
      ],
    },
  };
  const client = {
    credentials: { mailbox: 'nemo@example.com', method: 'oauth' },
    async listLabels() {
      return LABELS;
    },
    async listMessages() {
      return { messages: [{ id: 'm1' }] };
    },
    async getMessage() {
      return withAttachments;
    },
  } as unknown as GmailApiClient;
  const nameIs = (value: string): Expression =>
    ({ type: 'compare', op: 'eq', left: { type: 'edge_property', propertyTypeId: 'Name' }, right: { type: 'static', value } }) as Expression;

  async function attachments(options: { where?: Expression; limit?: number }) {
    const adapter = adapterOver(client);
    const [message] = await adapter.getRelated({ position: makeMetaPosition('gmail'), fieldId: 'Messages', direction: 'outgoing' });
    const found = await adapter.getRelated({ position: message!.position, fieldId: 'Attachments', direction: 'outgoing', ...options });
    return Promise.all(found.map((r) => adapter.getFieldValue({ position: r.position, fieldId: 'Name' })));
  }

  it('returns every attachment when a WHERE rides along, so the engine can keep the second one', async () => {
    expect(await attachments({ where: nameIs('b.pdf'), limit: 1 })).toEqual(['a.pdf', 'b.pdf']);
  });

  it('stops at the LIMIT with no WHERE', async () => {
    expect(await attachments({ limit: 1 })).toEqual(['a.pdf']);
  });
});
