// `@lf/whatsapp`: WhatsApp (the Meta Cloud API) as a module. The host hands it
// the install's credential (a Meta access token, the number it sends from,
// optionally a second number, Meta's base URL and a Twilio account whose
// media it owns), a fetch, and its files; the module builds a Meta client per
// call from them, so a credential edited between calls is read by the next
// one. `ctx.config.baseUrlOverride` (the dev loop's fake) wins over the
// credential's own base URL.
//
// Which Meta app speaks for an install is the host's call, made in the
// credential it hands over: the platform hands its one shared app (the
// deployment's `WHATSAPP_*`), listen-fire the user's own. Who may message it (OTP,
// phone links, team membership) stays with the host's doors.

import { z } from 'zod';

import { defineModule, type AdapterModuleDefinition, type ModuleContext } from 'module-kit/define';

import type { InboundCheck, InboundCheckInput } from 'movement-engine/public/adapter';

import { WhatsappAdapter, issuedTwilioMedia, type NodeFileHandover, type WhatsappSources } from './adapter';
import { META_GRAPH_BASE_URL, downloadMetaMedia, retryingMetaFetch, whatsappNumbers, type UploadBody } from './client';
import { NO_FILE_BYTES_IN_A_COMPONENT } from './file_bytes';
import { checkWhatsappInbound, type WhatsappInboundSources } from './inbound_check';
import { whatsappManifest } from './manifest';

/** The credential's fields. */
const whatsappCredential = z.object({
  accessToken: z.string(),
  phoneNumberId: z.string(),
  movementsPhoneNumberId: z.string().optional(),
  baseUrl: z.string().url().optional(),
  twilioAccountSid: z.string().optional(),
  webhookVerifyToken: z.string().optional(),
});

/** What a host knows that the module cannot. */
export interface WhatsappHost {
  /** The number people message, quoted in the manifest; none where it is
   *  each user's own. */
  movementsNumber?: string | null;
  /** Whether a URL is one the host exposed a file at: the platform's Meta door
   *  downloads each media item and hands the adapter such a URL. */
  exposedFileUrl?(url: string): boolean;
  /** The host takes media by Meta's id (`meta-media:<id>`), downloaded with
   *  the install's own token. Only where an install is its own Meta app (listen-fire):
   *  on a shared app any team could name any team's media id. */
  mediaById?: boolean;
}

/** What only a Node process can do with file bytes. The component has none of it, and a send that needs it says so. */
export interface NodeFileBytes {
  handover: NodeFileHandover;
  uploadBody: UploadBody;
}

/** The adapter's sources over a module context. */
export function whatsappSourcesWith(ctx: ModuleContext, host: WhatsappHost, node?: NodeFileBytes): WhatsappSources {
  const credential = async () => whatsappCredential.parse(await ctx.credential.fields());
  return {
    sender: async (phoneNumberId) => {
      const fields = await credential();
      return whatsappNumbers({
        accessToken: fields.accessToken,
        phoneNumberId: fields.phoneNumberId,
        ...(fields.movementsPhoneNumberId !== undefined ? { movementsPhoneNumberId: fields.movementsPhoneNumberId } : {}),
        graphBaseUrl: ctx.config.baseUrlOverride ?? fields.baseUrl ?? META_GRAPH_BASE_URL,
        fetch: ctx.fetch,
        log: ctx.log,
        ...(node === undefined ? {} : { uploadBody: node.uploadBody }),
      })(phoneNumberId);
    },
    issued: async (handle) => {
      if (host.exposedFileUrl?.(handle) === true) return true;
      let account: string | undefined;
      try {
        account = (await credential()).twilioAccountSid;
      } catch {
        // No readable credential: no Twilio account, so no Twilio media is its.
      }
      return issuedTwilioMedia(handle, account);
    },
    fetch: retryingMetaFetch(ctx.fetch, ctx.log),
    // Waits for file bodies: the host's file door reads a file whole into memory, and only a Node process can then upload it.
    readFile: node === undefined ? async () => { throw new Error(`WhatsappAdapter.createRecord: ${NO_FILE_BYTES_IN_A_COMPONENT}`); } : (file) => ctx.files.read(file),
    ...(host.mediaById === true
      ? {
          metaMedia: async (mediaId: string) => {
            const fields = await credential();
            const graphBaseUrl = ctx.config.baseUrlOverride ?? fields.baseUrl ?? META_GRAPH_BASE_URL;
            return downloadMetaMedia({ graphBaseUrl, accessToken: fields.accessToken, fetch: ctx.fetch, log: ctx.log }, mediaId);
          },
        }
      : {}),
    ...(node === undefined ? {} : { nodeHandover: node.handover }),
    log: ctx.log,
  };
}

/** The WhatsApp adapter as the module serves it: it also checks what Meta
 *  sends its door (the verification GET, signed deliveries). */
export class InboundWhatsappAdapter extends WhatsappAdapter {
  constructor(
    sources: WhatsappSources,
    private readonly inbound: WhatsappInboundSources,
  ) {
    super(sources);
  }

  async checkInbound(input: InboundCheckInput): Promise<InboundCheck> {
    return checkWhatsappInbound(input, this.inbound);
  }
}

/** `@lf/whatsapp` for a host that knows what `host` says; `node` is what a Node host adds for file bytes. */
export function defineWhatsappModule(host: WhatsappHost, node?: NodeFileBytes): AdapterModuleDefinition {
  return defineModule({
    kind: 'adapter',
    name: '@lf/whatsapp',
    manifest: whatsappManifest(host.movementsNumber ?? null),
    credentials: [
      {
        name: 'whatsapp',
        kind: 'static',
        fields: [
          { name: 'accessToken', label: 'Meta access token' },
          { name: 'phoneNumberId', label: 'Phone number id (the number it sends from)', secret: false },
          { name: 'movementsPhoneNumberId', label: 'A second phone number id, in the same Meta app', secret: false, optional: true },
          { name: 'baseUrl', label: 'Graph API base URL', secret: false, optional: true },
          { name: 'twilioAccountSid', label: 'Twilio account SID (its media are this install’s)', secret: false, optional: true },
          { name: 'webhookVerifyToken', label: 'Webhook verify token (what Meta presents when the webhook is registered)', optional: true },
        ],
      },
    ],
    // Adapter protocol 2.6: a message, reaction or location arrives on a root
    // edge, which names no record it hangs off (`key`).
    protocolMinor: 6,
    // Meta's verification GET is a handshake no declared scheme answers. The
    // key deliveries are signed with is the Meta app's secret.
    inbound: { providerKey: 'whatsapp', scheme: 'module' },
    create: (ctx) =>
      new InboundWhatsappAdapter(whatsappSourcesWith(ctx, host, node), {
        verifyToken: async () => {
          const token = (await ctx.credential.fields())['webhookVerifyToken'];
          return token !== undefined && token.trim() !== '' ? token : undefined;
        },
        mediaById: host.mediaById === true,
      }),
  });
}
