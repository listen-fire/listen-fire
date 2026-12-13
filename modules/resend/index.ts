// `@lf/resend`: inbound email through Resend as a module. Mail reaches a
// movement through the address the user set up at Resend, plus a key after a
// plus sign (`<box>+<key>@<domain>`). Resend posts a Svix signed notification
// to the connection's door; the module checks it, fetches the message with the
// connection's API key, and the message arrives on `Emails` with the same
// fields, edges and attachments `@lf/mailgun` gives.
//
// Everything the module needs is the connection's: the API key and base URL
// (`credential.ts`), the door's `whsec_` secret. It reads no environment.

import { defineModule, type ModuleContext } from 'module-kit/define';

import type { InboundCheck, InboundCheckInput } from 'movement-engine/public/adapter';

import { EmailAdapter, type EmailSources } from './adapter';
import { fetchResendAttachment } from './attachments';
import { RESEND_CREDENTIAL, resendAccessFrom } from './credential';
import { checkResendInbound, type ResendInboundSources } from './inbound';
import { EMAIL_MANIFEST } from './manifest';

/** The adapter's sources over a module context. */
export function resendSourcesFrom(ctx: ModuleContext): EmailSources {
  return {
    fetchAttachment: async (handle) => fetchResendAttachment(handle, await resendAccessFrom(ctx)),
  };
}

/** The email adapter with Resend's door: each message Resend posts is an
 *  arrival on `Emails`. */
export class ResendAdapter extends EmailAdapter {
  constructor(
    sources: EmailSources,
    private readonly inbound: ResendInboundSources,
  ) {
    super(sources);
  }

  async checkInbound(input: InboundCheckInput): Promise<InboundCheck> {
    return checkResendInbound(input, this.inbound);
  }
}

export const resendModule = defineModule({
  kind: 'adapter',
  name: '@lf/resend',
  manifest: EMAIL_MANIFEST,
  credentials: [RESEND_CREDENTIAL],
  // An arrival on a root edge names no key (adapter protocol 2.6).
  protocolMinor: 6,
  // Resend signs by Svix, not a scheme the host knows: the module checks it.
  inbound: { providerKey: 'resend', scheme: 'module' },
  create: (ctx) => new ResendAdapter(resendSourcesFrom(ctx), { access: () => resendAccessFrom(ctx) }),
});

export default resendModule;

export * from './adapter';
export * from './address';
export * from './api';
export * from './attachments';
export * from './credential';
export * from './email_manifest';
export * from './inbound';
export * from './manifest';
export * from './svix';
export * from './types';
