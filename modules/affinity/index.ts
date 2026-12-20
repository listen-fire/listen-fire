// `@lf/affinity`: Affinity as a module. The host hands it the install's
// credential (an API key, optionally a base URL and the account's webhook
// signature key), a fetch and its files; every request goes through that
// fetch. Each call gets its own client, and the workspace's cached shape is
// shared by every client on that key. `ctx.config.baseUrlOverride` (the dev loop's fake) wins over
// the credential's own base URL. Deliveries are signed with the account's
// webhook signature key; the host refuses one with a bad signature, and hands
// the rest to `preprocessInbound`, whose arrivals land on each changed
// record's `Changes`.

import { defineModule, type ModuleContext } from 'module-kit';

import { affinityAdapterPerCall } from './adapter';
import { AFFINITY_LIMITS, affinityCredsParser, getAffinityClient, type AffinityAPIClient } from './api_client';
import { AFFINITY_MANIFEST } from './manifest';

/** The client the context's credential reaches Affinity with. */
export function affinityClientFrom(ctx: ModuleContext): () => Promise<AffinityAPIClient> {
  return async () => {
    const parsed = affinityCredsParser.safeParse(await ctx.credential.fields());
    if (!parsed.success) {
      throw new Error(`Affinity: the connected credential is malformed (${parsed.error.message}). Connect Affinity again.`);
    }
    return getAffinityClient(parsed.data.apiKey, ctx.config.baseUrlOverride ?? parsed.data.baseUrl, { fetch: ctx.fetch });
  };
}

export const affinityModule = defineModule({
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
      files: ctx.files,
      fetch: ctx.fetch,
    }),
});

export default affinityModule;

export * from './adapter';
export * from './api_client';
export * from './changes';
export * from './common';
export * from './employer_association';
export * from './manifest';
export * from './operations';
export * from './shared';
export * from './types';
export * from './write_failures';
