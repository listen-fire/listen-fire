// The manifest every email module declares: the same description, listen and
// vocabulary, named for the provider that carries the mail.
//
// Shared: `@lf/resend` and `@lf/mailgun` each hold this file, byte for byte
// the same (scripts/check-email-shared.cjs).

import type { AdapterManifest } from 'movement-engine/public/adapter';

import { EMAILS_EDGE, EMAIL_KEY_FIELD } from './types';

/**
 * Static manifest. Source-only — no write methods (so NOT a target). No meta
 * root. `provider` is the name a person knows the provider by.
 */
export function emailManifest(input: { adapterType: string; provider: string }): AdapterManifest {
  const { adapterType, provider } = input;
  return {
    adapterType,
    displayName: provider,
    category: 'Email',
    description:
      `Inbound email through ${provider}. Mail sent to the address you set up ` +
      `at ${provider} runs a movement on each message — sender, subject, body, ` +
      'and attachments.',
    triggerExpectation:
      'Fires once per email actually delivered to the address you set up at ' +
      `${provider}, plus a key after a plus sign (<box>+<key>@<domain>) — it ` +
      'does NOT read an existing inbox or see mail sent elsewhere. The user ' +
      'must forward or send mail to that address for it to fire; the listen ' +
      'names the plus-suffix as `e.Key`, so different keys route different ' +
      'mail. Describe it as "when an email is sent to your inbound address", ' +
      'not "when you get an email".',
    supportedTriggers: ['webhook'],
    methods: [
      'listEntryPoints', 'describe', 'edgesFrom', 'getFieldValue', 'getRelated',
      'resolveFileRef',
    ],
    // A 0.12 `listen to inbox { key: "deals" }` is
    // `listen to inbox-[e:Emails WHERE e.Key == "deals"]->` (`listen-fire upgrade`).
    // One with no key heard the mail sent to the box itself (the empty key);
    // 0.12 compared keys lowercased.
    listenSettingsBecome: {
      path: [EMAILS_EDGE],
      aliases: ['e'],
      paramFrom: 'Email',
      keys: { key: { hop: 0, field: EMAIL_KEY_FIELD, op: 'eq', absent: '', lowercase: true } },
    },
    vocabulary: {
      icon: {
        d: 'M4 4h16c1.1 0 2 .9 2 2v12c0 1.1-.9 2-2 2H4c-1.1 0-2-.9-2-2V6c0-1.1.9-2 2-2zm16 2l-8 5-8-5v2l8 5 8-5V6z',
        fill: true,
      },
      // Email has one implicit channel, so everything lives under `default`.
      //
      // The address phrasing says what the reader has to DO, because this
      // channel only ever fires on mail they send to that address themselves
      // (see `triggerExpectation`): "arrives at" reads like a mailbox being
      // watched, which is the one thing it is not. The key phrasing is the
      // fallback while no address is known.
      eventPhrase: {
        default: [
          { template: 'When you send an email to {address}' },
          { template: 'When an email arrives tagged `{key}`' },
          { template: 'When an email arrives' },
        ],
      },
    },
  };
}
