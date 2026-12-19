// `@lf/mailgun`: inbound email through Mailgun as a module. Mail reaches a
// movement through the address the user set up at Mailgun, plus a key after
// a plus sign (`<box>+<key>@<domain>`). Mailgun posts each message as a
// signed form to the connection's door, and it arrives on `Emails` with the
// same fields, edges and attachments `@lf/resend` gives.
//
// Everything the module needs is the connection's: the door's signing key,
// and for attachments the API key and sending domain (`credential.ts`). It
// reads no environment.

import { defineModule, type ModuleContext } from 'module-kit/define';

import type { InboundCheck, InboundCheckInput } from 'movement-engine/public/adapter';

import { EmailAdapter, type EmailSources } from './adapter';
import { fetchMailgunAttachment } from './attachments';
import { MAILGUN_CREDENTIAL, mailgunAccessFrom } from './credential';
import { MAILGUN_SETTING_DECLARATIONS, MAILGUN_SIGNING_FIELDS, signatureMaxAgeFrom } from './form';
import { checkMailgunInbound, type MailgunInboundSources } from './inbound';
import { EMAIL_MANIFEST } from './manifest';

/** The adapter's sources over a module context. */
export function mailgunSourcesFrom(ctx: ModuleContext): EmailSources {
  return {
    fetchAttachment: async (handle) => fetchMailgunAttachment(handle, await mailgunAccessFrom(ctx)),
  };
}

/** The email adapter with Mailgun's door: each message Mailgun posts is an
 *  arrival on `Emails`. */
export class MailgunAdapter extends EmailAdapter {
  constructor(
    sources: EmailSources,
    private readonly inbound: MailgunInboundSources,
  ) {
    super(sources);
  }

  async checkInbound(input: InboundCheckInput): Promise<InboundCheck> {
    return checkMailgunInbound(input, this.inbound);
  }
}

export const mailgunModule = defineModule({
  kind: 'adapter',
  name: '@lf/mailgun',
  manifest: EMAIL_MANIFEST,
  // How old a post's signature may be: an operator sets it at connect (`--setting`).
  settings: MAILGUN_SETTING_DECLARATIONS,
  credentials: [MAILGUN_CREDENTIAL],
  // An arrival on a root edge names no key (adapter protocol 2.6).
  protocolMinor: 6,
  // Mailgun signs by form fields, not a scheme the host knows: the module
  // checks it. A kept request holds none of the signing fields.
  inbound: { providerKey: 'mailgun', scheme: 'module', redactFields: [...MAILGUN_SIGNING_FIELDS] },
  create: (ctx) =>
    new MailgunAdapter(mailgunSourcesFrom(ctx), {
      nowSeconds: () => Math.floor(Date.now() / 1000),
      maxAgeSeconds: () => signatureMaxAgeFrom(ctx.config.constructionArgs),
    }),
});

export default mailgunModule;

export * from './adapter';
export * from './address';
export * from './attachments';
export * from './credential';
export * from './email_manifest';
export * from './form';
export * from './inbound';
export * from './manifest';
export * from './types';
