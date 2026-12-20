// `@lf/resend` as a module over a host context. Everything it needs is the
// connection's: the API key and base URL (`credential.ts`), the door's
// `whsec_` secret. It reads no environment. The host lends it the doors that
// move a file's bytes (`lf.capabilities: ["files"]`): an attachment is
// answered with the download's response body, which the kit stores.

import { defineFilesModule } from 'module-kit/define';
import { fileHandle } from 'engine-contracts/adapter';

import type { FileRef, InboundCheck, InboundCheckInput } from 'movement-engine/public/adapter';

import { EmailAdapter, type EmailSources } from './adapter';
import { fetchResendAttachment } from './attachments';
import { RESEND_CREDENTIAL, resendAccessFrom } from './credential';
import { checkResendInbound, type ResendInboundSources } from './inbound';
import { EMAIL_MANIFEST } from './manifest';

/** The shared adapter's `resolveFileRef` answers a Node stream; this module answers the body itself (`defineResendModule`), so the shared door is never taken. */
const SOURCES: EmailSources = {
  fetchAttachment: async () => {
    throw new Error('resend: an attachment is read through the host’s file door, not through the shared adapter’s stream.');
  },
};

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
    credentials: [RESEND_CREDENTIAL],
    // An arrival on a root edge names no key (adapter protocol 2.6).
    protocolMinor: 6,
    // Resend signs by Svix, not a scheme the host knows: the module checks it.
    inbound: { providerKey: 'resend', scheme: 'module' },
    create: (ctx) => {
      const adapter = new ResendAdapter(SOURCES, { access: () => resendAccessFrom(ctx) });
      // A download is answered with the response body, which the kit stores through the host.
      return Object.assign(adapter, {
        resolveFileRef: async (input: { ref: FileRef }) => {
          const handle = fileHandle(input.ref);
          if (!handle) throw new Error('resend.resolveFileRef: FileRef has no source handle to resolve.');
          const answer = await fetchResendAttachment(handle, await resendAccessFrom(ctx));
          const size = answer.size ?? input.ref.size;
          return { ...answer, ...(size !== undefined ? { size } : {}) };
        },
      });
    },
  });
}
