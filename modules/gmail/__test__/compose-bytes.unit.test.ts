// The message builder no longer uses Node's Buffer or crypto. The same messages
// go through the builder as it was (fixtures/compose_with_buffer.ts, which uses
// Buffer) and as it is, with one fixed boundary, and the `raw` strings Gmail
// would be handed are compared whole.

import { buildRfc2822, toGmailRaw, type GmailOutboundMessage } from '../compose';
import * as before from './fixtures/compose_with_buffer';

const boundary = () => '=_fixed_boundary';
const bytes = (length: number): Uint8Array => Uint8Array.from({ length }, (_, i) => (i * 31 + 7) & 0xff);

const messages: Record<string, GmailOutboundMessage> = {
  'plain text': { from: 'me@example.com', to: ['a@example.com'], subject: 'Hi', bodyText: 'Hello', date: new Date(Date.UTC(2026, 11, 13, 9, 30)) },
  'non ASCII everywhere': {
    // A bare From: an ASCII name is now written in quotes, which the builder as it was did not do.
    from: 'rita@acme.com',
    to: ['"Zoë Ünal" <zoe@example.com>', 'b@example.com'],
    cc: ['"日本語" <c@example.com>'],
    subject: 'Résumé — 日本語 ✓',
    bodyText: 'Grüße\n'.repeat(40),
    bodyHtml: '<p>Grüße 😀</p>',
    inReplyTo: '<parent@acme.com>',
    references: ['<root@acme.com>', '<parent@acme.com>'],
    date: new Date(Date.UTC(2026, 11, 13, 9, 30)),
  },
  'attachments of every length near a line': {
    from: 'me@example.com',
    to: ['a@example.com'],
    subject: 'Files',
    bodyText: 'See attached',
    attachments: [0, 1, 2, 3, 56, 57, 58, 113, 114, 115, 5000].map((length) => ({ filename: `f${length}.bin`, contentType: 'application/octet-stream', content: bytes(length) })),
    date: new Date(Date.UTC(2026, 11, 13, 9, 30)),
  },
};

describe.each(Object.entries(messages))('the same message, built with and without Buffer: %s', (_name, message) => {
  it('is the same RFC 2822 text and the same raw field', () => {
    const buffered = { ...message, attachments: message.attachments?.map((a) => ({ ...a, content: Buffer.from(a.content) })) };
    const old = before.buildRfc2822(buffered, { boundary });
    const now = buildRfc2822(message, { boundary });
    expect(now).toBe(old);
    expect(toGmailRaw(now)).toBe(before.toGmailRaw(old));
  });
});

it('a boundary nobody chose is a fresh random one each time, in the same shape as before', () => {
  const message = messages['attachments of every length near a line'];
  const first = /boundary="([^"]+)"/.exec(buildRfc2822(message))?.[1];
  const second = /boundary="([^"]+)"/.exec(buildRfc2822(message))?.[1];
  expect(first).toMatch(/^=_listen_fire_[0-9a-f]{32}$/);
  expect(second).toMatch(/^=_listen_fire_[0-9a-f]{32}$/);
  expect(first).not.toBe(second);
});
