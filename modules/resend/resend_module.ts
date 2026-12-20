// `@lf/resend` as a module over a host context. Everything it needs is the
// connection's: the API key and base URL (`credential.ts`), the door's
// `whsec_` secret. It reads no environment. The host lends it the doors that
// move a file's bytes (`lf.capabilities: ["files"]`): an attachment is
// answered with the download's response body, which the kit stores.

import { defineFilesModule } from 'module-kit/define';

import type { FileRef, InboundCheck, InboundCheckInput } from 'movement-engine/public/adapter';

import { RESEND_SETTING_DECLARATIONS, bodyTextCharactersFrom, signatureMaxAgeFrom } from './api';
import { EmailAdapter, type EmailSources } from './adapter';
import { fetchResendAttachment } from './attachments';
import { RESEND_CREDENTIAL, resendAccessFrom } from './credential';
import { checkResendInbound, type ResendInboundSources } from './inbound';
import { EMAIL_MANIFEST } from './manifest';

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

/** `@lf/resend`. */
export function defineResendModule() {
  return defineFilesModule({
    kind: 'adapter',
    name: '@lf/resend',
    manifest: EMAIL_MANIFEST,
    // How many attachments one email may list, and how old a delivery's signature may be: an operator sets them at connect (`--setting`).
    settings: RESEND_SETTING_DECLARATIONS,
    credentials: [RESEND_CREDENTIAL],
    // An arrival on a root edge names no key (adapter protocol 2.6).
    protocolMinor: 6,
    // Resend signs by Svix, not a scheme the host knows: the module checks it.
    inbound: { providerKey: 'resend', scheme: 'module' },
    create: (ctx) => {
      const adapter = new ResendAdapter(
        {
          fetchAttachment: async (handle) => fetchResendAttachment(handle, await resendAccessFrom(ctx)),
          bodyTextCharacters: () => bodyTextCharactersFrom(ctx.config.constructionArgs),
        },
        {
          access: () => resendAccessFrom(ctx),
          signatureMaxAgeSeconds: () => signatureMaxAgeFrom(ctx.config.constructionArgs),
          bodyTextCharacters: () => bodyTextCharactersFrom(ctx.config.constructionArgs),
        },
      );
      // A download is answered with the response body, which the kit stores through the host.
      return Object.assign(adapter, { resolveFileRef: (input: { ref: FileRef }) => adapter.download(input) });
    },
  });
}
