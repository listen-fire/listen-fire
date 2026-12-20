// `@lf/gmail`: one Gmail mailbox as a module. The host hands it the install's
// credential (the mailbox and its tokens, kept fresh by the host: the module
// never refreshes, and never sees a service account key) and a fetch.
// `ctx.config.baseUrlOverride` (the dev loop's fake) replaces Google's root
// URL. Every request goes through `ctx.fetch`, sent again where the kit's
// standard says it may be.
// Arriving mail and labels are its two polled edges (`Messages`,
// `Labelings`); there is no push route. An attachment's bytes are read into
// the host's file store (`attachments.ts`).

import type { FileRef } from 'movement-engine/public/adapter';
import { defineFilesModule, type PollEdgeInput } from 'module-kit/define';

import { GmailAdapter } from './adapter';
import { readStoredFile } from './attachments';
import { GMAIL_CREDENTIAL, GMAIL_DRAFTS_CREDENTIAL, gmailClientFrom } from './credential';
import { GMAIL_MANIFEST } from './manifest';
import { GmailPollSource } from './poll';
import { GMAIL_SETTING_DECLARATIONS, gmailSettingsFrom } from './settings';
import { GMAIL_POLL_EVERY_SECONDS } from './types';

/** `@lf/gmail`: the module the Node entry (`index.ts`) and the component (`component.ts`) both serve. */
export function defineGmailModule() {
  return defineFilesModule({
    kind: 'adapter',
    name: '@lf/gmail',
    manifest: GMAIL_MANIFEST,
    // How far one walk of `Messages` reads; a value that cannot be read fails the call (`settings.ts`).
    settings: GMAIL_SETTING_DECLARATIONS,
    credentials: [GMAIL_CREDENTIAL, GMAIL_DRAFTS_CREDENTIAL],
    // Adapter protocol 2.6: `Messages` and `Labelings` are listenable edges, polled.
    protocolMinor: 6,
    poll: { intervalSeconds: GMAIL_POLL_EVERY_SECONDS },
    create: (ctx) => {
      const client = gmailClientFrom(ctx);
      const settings = gmailSettingsFrom(ctx.config.constructionArgs);
      const adapter = new GmailAdapter({ client, readFile: (ref, input) => readStoredFile(ctx, ref, input), log: ctx.log, settings });
      const source = new GmailPollSource(client, { settings, log: ctx.log, kv: ctx.kv });
      return Object.assign(adapter, {
        // The attachment's bytes are answered as a source; the kit stores them through the host.
        resolveFileRef: (input: { ref: FileRef }) => adapter.download(input),
        poll: async (input: PollEdgeInput) => {
          return source.poll(input);
        },
      });
    },
  });
}
