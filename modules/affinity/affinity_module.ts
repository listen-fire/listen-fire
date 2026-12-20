// `@lf/affinity`: Affinity as a module. The host hands it the install's
// credential (an API key, optionally a base URL and the account's webhook
// signature key), a fetch and its files; every request goes through that
// fetch, and a file's bytes are read as a stream and sent as one multipart part. Each call gets its own client, and the workspace's cached shape is
// shared by every client on that key. `ctx.config.baseUrlOverride` (the dev loop's fake) wins over
// the credential's own base URL. Deliveries are signed with the account's
// webhook signature key; the host refuses one with a bad signature, and hands
// the rest to `preprocessInbound`, whose arrivals land on each changed
// record's `Changes`.

import { defineFilesModule, type ModuleContext, type ModuleFileStreams } from 'module-kit/define';

import { affinityAdapterPerCall } from './adapter';
import { AFFINITY_LIMITS, affinityCredsParser, getAffinityClient, type AffinityAPIClient } from './api_client';
import { AFFINITY_MANIFEST } from './manifest';
import { AFFINITY_SETTING_DECLARATIONS, heldShapesFrom, interactionPagesFrom, interactionWindowsFrom, judgeCandidatesFrom, pageSizeFrom, refusedKeySecondsFrom, schemaCacheSecondsFrom, searchRecordsFrom } from './settings';

/** The client the context's credential reaches Affinity with. */
export function affinityClientFrom(ctx: ModuleContext<ModuleFileStreams>): () => Promise<AffinityAPIClient> {
  return async () => {
    const parsed = affinityCredsParser.safeParse(await ctx.credential.fields());
    if (!parsed.success) {
      throw new Error(`Affinity: the connected credential is malformed (${parsed.error.message}). Connect Affinity again.`);
    }
    return getAffinityClient(parsed.data.apiKey, ctx.config.baseUrlOverride ?? parsed.data.baseUrl, {
      fetch: ctx.fetch,
      searchRecords: () => searchRecordsFrom(ctx.config.constructionArgs),
      interactionPages: () => interactionPagesFrom(ctx.config.constructionArgs),
      schemaCacheSeconds: () => schemaCacheSecondsFrom(ctx.config.constructionArgs),
      refusedKeySeconds: () => refusedKeySecondsFrom(ctx.config.constructionArgs),
      heldShapes: () => heldShapesFrom(ctx.config.constructionArgs),
      pageSize: () => pageSizeFrom(ctx.config.constructionArgs),
    });
  };
}

/** `@lf/affinity`. */
export function defineAffinityModule() {
  return defineFilesModule({
    kind: 'adapter',
    name: '@lf/affinity',
    manifest: AFFINITY_MANIFEST,
    // The stored payload the connect form writes.
    credentials: [
      {
        name: 'affinity',
        kind: 'static',
        fields: [
          { name: 'apiKey', label: 'API key' },
          { name: 'baseUrl', label: 'Base URL', secret: false, optional: true },
          { name: 'webhookSignatureKey', label: 'Webhook signature key', optional: true },
        ],
      },
    ],
    // Four requests in flight per credential. Every request goes through
    // `ctx.fetch`, so the host counts and holds each one, retries included.
    settings: AFFINITY_SETTING_DECLARATIONS,
    limits: AFFINITY_LIMITS,
    hostLimits: true,
    // Today's provider key and header chain, so every registered webhook URL and
    // every valid signature keeps working.
    inbound: {
      providerKey: 'affinity',
      scheme: 'affinity_hex_or_b64',
      signatureHeaders: ['x-affinity-webhook-signature', 'x-affinity-signature', 'x-signature', 'x-webhook-signature'],
    },
    // Adapter protocol 2.6: a record's change arrives carrying the record
    // (`parents`), `about` it and `occurredAt`, and its webhook is registered
    // for an edge (`ensureEventSubscription({ edge })`).
    protocolMinor: 6,
    create: (ctx) =>
      affinityAdapterPerCall({
        tenant: ctx.config.tenant,
        client: affinityClientFrom(ctx),
        judgeCandidates: () => judgeCandidatesFrom(ctx.config.constructionArgs),
        interactionWindows: () => interactionWindowsFrom(ctx.config.constructionArgs),
        files: ctx.files,
      }),
  });
}
