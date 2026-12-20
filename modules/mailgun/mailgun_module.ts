// `@lf/mailgun` as a module over a host context. Everything it needs is the
// connection's: the door's signing key, and for attachments the API key and
// sending domain (`credential.ts`). It reads no environment. The host lends it
// the doors that move a file's bytes (`lf.capabilities: ["files"]`): an
// attachment is answered with the download's response body, which the kit
// stores.

import { defineFilesModule } from 'module-kit/define';

import type { FileRef, InboundCheck, InboundCheckInput } from 'movement-engine/public/adapter';

import { EmailAdapter, type EmailSources } from './adapter';
import { fetchMailgunAttachment } from './attachments';
import { MAILGUN_CREDENTIAL, mailgunAccessFrom } from './credential';
import { MAILGUN_SETTING_DECLARATIONS, MAILGUN_SIGNING_FIELDS, bodyTextCharactersFrom, signatureMaxAgeFrom } from './form';
import { checkMailgunInbound, type MailgunInboundSources } from './inbound';
import { EMAIL_MANIFEST } from './manifest';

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

/** `@lf/mailgun`. */
export function defineMailgunModule() {
  return defineFilesModule({
    kind: 'adapter',
    name: '@lf/mailgun',
    manifest: EMAIL_MANIFEST,
    // How old a post's signature may be, and how long the text of an HTML email may be: an operator sets them at connect (`--setting`).
    settings: MAILGUN_SETTING_DECLARATIONS,
    credentials: [MAILGUN_CREDENTIAL],
    // An arrival on a root edge names no key (adapter protocol 2.6).
    protocolMinor: 6,
    // Mailgun signs by form fields, not a scheme the host knows: the module
    // checks it. A kept request holds none of the signing fields.
    inbound: { providerKey: 'mailgun', scheme: 'module', redactFields: [...MAILGUN_SIGNING_FIELDS] },
    create: (ctx) => {
      const adapter = new MailgunAdapter(
        {
          fetchAttachment: async (handle) => fetchMailgunAttachment(handle, await mailgunAccessFrom(ctx)),
          bodyTextCharacters: () => bodyTextCharactersFrom(ctx.config.constructionArgs),
        },
        {
          nowSeconds: () => Math.floor(Date.now() / 1000),
          maxAgeSeconds: () => signatureMaxAgeFrom(ctx.config.constructionArgs),
          bodyTextCharacters: () => bodyTextCharactersFrom(ctx.config.constructionArgs),
        },
      );
      // A download is answered with the response body, which the kit stores through the host.
      return Object.assign(adapter, { resolveFileRef: (input: { ref: FileRef }) => adapter.download(input) });
    },
  });
}
