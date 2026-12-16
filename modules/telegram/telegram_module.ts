// `@lf/telegram`: Telegram as a module. The host hands it the install's
// credential (a bot token, and optionally a base URL) and a fetch; the module
// builds a bot client per call from them, so a credential edited between
// calls is read by the next one. `ctx.config.baseUrlOverride` (the dev loop's
// fake) wins over the credential's own base URL.
//
// Which bot speaks for an install is the host's call, made in the credential
// it hands over: the platform fills a team's empty credential with its shared
// bot's token; listen-fire hands the user's own.

import { z } from 'zod';

import { defineFilesModule, type ModuleContext, type ModuleFileStreams } from 'module-kit/define';

import type { FileRef } from 'engine-contracts';

import { TelegramAdapter, type TelegramSources } from './adapter';
import { TELEGRAM_MANIFEST } from './manifest';
import { TelegramClient } from './write';

/** The stored credential: a bot token, blank on a credential that connects
 *  a host's shared bot, and an optional base URL. */
const telegramCredential = z.object({
  botToken: z.string().optional(),
  baseUrl: z.string().url().optional(),
});

/** The adapter's sources over a module context. */
export function telegramSourcesWith(ctx: ModuleContext<ModuleFileStreams>): TelegramSources {
  return {
    client: async () => {
      let fields: unknown;
      try {
        fields = await ctx.credential.fields();
      } catch (err) {
        ctx.log.warn('[TelegramAdapter] the install has no readable credential', {
          error: err instanceof Error ? err.message : String(err),
        });
        return null;
      }
      const parsed = telegramCredential.safeParse(fields);
      if (!parsed.success) return null;
      const { botToken, baseUrl } = parsed.data;
      if (botToken === undefined || botToken.trim().length === 0) return null;
      return new TelegramClient(botToken, ctx.config.baseUrlOverride ?? baseUrl, ctx.fetch, { log: ctx.log });
    },
    missingClient: (op) =>
      `TelegramAdapter.${op}: no usable Telegram bot token for this install. ` +
      `Connect a Telegram credential holding the bot's token.`,
    ...(ctx.config.credentialRef !== undefined ? { credentialRef: ctx.config.credentialRef } : {}),
    log: ctx.log,
  };
}

/** `@lf/telegram`. */
export function defineTelegramModule() {
  return defineFilesModule({
    kind: 'adapter',
    name: '@lf/telegram',
    manifest: TELEGRAM_MANIFEST,
    // The stored payload the connect form writes: `{ botToken?, baseUrl? }`.
    credentials: [
      {
        name: 'telegram',
        kind: 'static',
        fields: [
          { name: 'botToken', label: 'Bot token (from @BotFather)', optional: true },
          { name: 'baseUrl', label: 'Base URL', secret: false, optional: true },
        ],
      },
    ],
    // A team's own bot is registered by the platform with a random
    // `secret_token`, which Telegram echoes on every delivery; a delivery
    // without it is refused.
    inbound: {
      providerKey: 'telegram',
      scheme: 'telegram_secret_token',
      signatureHeaders: ['x-telegram-bot-api-secret-token'],
    },
    // Adapter protocol 2.6: a message arrives on the root `Messages` edge,
    // which names no record it hangs off (`key`).
    protocolMinor: 6,
    create: (ctx) => {
      const adapter = new TelegramAdapter(telegramSourcesWith(ctx));
      // A download is answered with the response body, which the kit stores through the host.
      return Object.assign(adapter, { resolveFileRef: (input: { ref: FileRef }) => adapter.download(input) });
    },
  });
}
