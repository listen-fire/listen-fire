// `@lf/whatsapp`: WhatsApp (the Meta Cloud API) as a module. The host hands it
// the install's credential (a Meta access token, the number it sends from,
// optionally a second number and Meta's base URL), a fetch, and its files as streams; the module builds a Meta client per
// call from them, so a credential edited between calls is read by the next
// one. `ctx.config.baseUrlOverride` (the dev loop's fake) wins over the
// credential's own base URL.
//
// Which Meta app speaks for an install is the host's call, made in the
// credential it hands over: the platform hands its one shared app (the
// deployment's `WHATSAPP_*`), listen-fire the user's own. Who may message it (OTP,
// phone links, team membership) stays with the host's doors.

import { z } from 'zod';

import { defineFilesModule, type ModuleContext, type ModuleFileStreams } from 'module-kit/define';

import type { FileRef, InboundCheck, InboundCheckInput } from 'movement-engine/public/adapter';

import { WhatsappAdapter, type WhatsappSources } from './adapter';
import { META_GRAPH_BASE_URL, whatsappNumbers } from './client';
import { checkWhatsappInbound, type WhatsappInboundSources } from './inbound_check';
import { whatsappManifest } from './manifest';
import { WHATSAPP_ADAPTER_TYPE } from './types';
import { downloadMetaMedia, downloadIssuedMedia } from './media_download';

/** The credential's fields. */
const whatsappCredential = z.object({
  accessToken: z.string(),
  phoneNumberId: z.string(),
  movementsPhoneNumberId: z.string().optional(),
  baseUrl: z.string().url().optional(),
  webhookVerifyToken: z.string().optional(),
});

/** The one field the Twilio way's credential held. */
const TWILIO_ACCOUNT_FIELD = 'twilioAccountSid';

/** A user who skipped the optional prompt in an older release may have it stored empty, which names no account. */
function namesAnAccount(value: unknown): boolean {
  return typeof value !== 'string' || value.trim().length > 0;
}

/** The credential as the module accepts it: a Meta access token and phone number id. One that names a Twilio account is refused by name, never read as a Meta credential. (A strict schema would refuse the fields a host adds to a credential, such as a webhook secret.) */
export function readWhatsappCredential(fields: unknown): z.infer<typeof whatsappCredential> {
  const refused = typeof fields === 'object' && fields !== null && TWILIO_ACCOUNT_FIELD in fields && namesAnAccount(fields[TWILIO_ACCOUNT_FIELD]);
  if (refused) {
    throw new Error(
      `whatsapp: the credential names a Twilio account (${TWILIO_ACCOUNT_FIELD}), and WhatsApp through Twilio is no longer supported. This module reaches WhatsApp through Meta's Cloud API only: connect it with a Meta access token and the phone number id it sends from.`,
    );
  }
  const parsed = whatsappCredential.safeParse(fields);
  if (parsed.success) return parsed.data;
  throw new Error(`whatsapp: the credential is not a Meta Cloud API credential (${parsed.error.issues.map((issue) => `${issue.path.join('.') || 'credential'}: ${issue.message}`).join('; ')}): it needs a Meta access token and the phone number id it sends from.`);
}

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

/** The adapter's sources over a module context. */
export function whatsappSourcesWith(ctx: ModuleContext<ModuleFileStreams>, host: WhatsappHost): WhatsappSources {
  const credential = async () => readWhatsappCredential(await ctx.credential.fields());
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
      })(phoneNumberId);
    },
    issued: async (handle) => {
      if (host.exposedFileUrl?.(handle) === true) return true;
      return WHATSAPP_ADAPTER_TYPE;
    },
    issuedMedia: (url) => downloadIssuedMedia({ fetch: ctx.fetch, log: ctx.log }, url),
    files: { read: (file) => ctx.files.read(file) },
    ...(host.mediaById === true
      ? {
          metaMedia: async (mediaId: string) => {
            const fields = await credential();
            const graphBaseUrl = ctx.config.baseUrlOverride ?? fields.baseUrl ?? META_GRAPH_BASE_URL;
            return downloadMetaMedia({ graphBaseUrl, accessToken: fields.accessToken, fetch: ctx.fetch, log: ctx.log }, mediaId);
          },
        }
      : {}),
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

/** `@lf/whatsapp` for a host that knows what `host` says. */
export function defineWhatsappModule(host: WhatsappHost) {
  return defineFilesModule({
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
    create: (ctx) => {
      const adapter = new InboundWhatsappAdapter(whatsappSourcesWith(ctx, host), {
        verifyToken: async () => {
          const token = readWhatsappCredential(await ctx.credential.fields()).webhookVerifyToken;
          return token !== undefined && token.trim() !== '' ? token : undefined;
        },
        mediaById: host.mediaById === true,
      });
      // A download is answered with the response body, which the kit stores through the host.
      return Object.assign(adapter, { resolveFileRef: (input: { ref: FileRef }) => adapter.download(input) });
    },
  });
}
