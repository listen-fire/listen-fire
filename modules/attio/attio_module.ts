// `@lf/attio`: Attio as a module, with no Node in this file: `index.ts` gives
// it the Node-only pieces of file bytes (`node_stream.ts`), `component.ts`
// gives it none. The host hands it the install's OAuth
// credential (the protocol's access token, optionally a base URL), a fetch and
// its files. A connection holds one of two credentials: an OAuth sign-in
// (`attio`) or a static access token the user created in Attio
// (`attio_token`); both reach the client as the same bearer token; the module builds one client per token, so a workspace's cached
// attributes are shared by every install on that token. Attio's tokens do not
// expire. `ctx.config.baseUrlOverride` (the dev loop's fake) wins over the
// credential's own base URL. Deliveries are signed with the secret Attio
// issued for the webhook; the host refuses one with no secret or a bad
// signature, and hands the rest to `preprocessInbound`, whose arrivals land
// on each changed record's `Changes`.

import { defineModule, type ModuleContext } from 'module-kit/define';

import { AttioAdapter } from './adapter';
import { getAttioClient, type AttioAPIClient } from './api_client';
import type { AttioNodeFileBytes } from './file_bytes';
import { ATTIO_MANIFEST } from './manifest';
import { attioOAuth2 } from './oauth';

/** The client the context's credential reaches Attio with, over the context's fetch. */
export function attioClientFrom(ctx: ModuleContext, node?: AttioNodeFileBytes): () => Promise<AttioAPIClient> {
  return async () => {
    const fields = await ctx.credential.fields();
    const token = fields.access_token ?? fields.accessToken;
    if (token === undefined || token === '') {
      throw new Error('Attio: the connected credential holds no access token. Connect Attio again.');
    }
    const baseUrl = ctx.config.baseUrlOverride ?? fields.baseUrl;
    return getAttioClient(token, baseUrl === '' ? undefined : baseUrl, { fetch: ctx.fetch, ...(node === undefined ? {} : { prepareUpload: node.prepareUpload }) });
  };
}

/** `@lf/attio`; `node` is what only a Node process can do with file bytes, and a component has none. */
export function defineAttioModule(node?: AttioNodeFileBytes) {
  return defineModule({
    kind: 'adapter',
    name: '@lf/attio',
    manifest: ATTIO_MANIFEST,
    credentials: [
      {
        name: 'attio',
        kind: 'oauth2',
        oauth2: attioOAuth2,
        fields: [
          { name: 'baseUrl', label: 'Base URL', secret: false, optional: true },
          // The id of the API token Attio assigns to the access token, captured
          // at connect; a delivery caused by our own write carries it as actor.
          { name: 'apiTokenId', label: 'API token id', secret: false, optional: true },
        ],
      },
      // An access token made in Attio (Workspace settings, Developers), entered
      // once and never refreshed. The field names are the contract with the
      // platform's connect page.
      {
        name: 'attio_token',
        kind: 'static',
        fields: [
          { name: 'accessToken', label: 'Access token' },
          { name: 'baseUrl', label: 'Base URL', secret: false, optional: true },
        ],
      },
    ],
    // Today's provider key and header chain, so every registered webhook URL and
    // every valid signature keeps working.
    inbound: {
      providerKey: 'attio',
      scheme: 'attio',
      signatureHeaders: ['attio-signature', 'x-attio-signature', 'x-airtable-content-mac', 'x-webhook-signature'],
      // Attio issues each webhook's secret when it is registered.
      secretIssuedBy: 'provider',
    },
    // Adapter protocol 2.6: a record's change arrives carrying the record
    // (`parents`), `about` it and `occurredAt`, and its webhook is registered
    // for an edge (`ensureEventSubscription({ edge })`).
    protocolMinor: 6,
    create: (ctx) =>
      new AttioAdapter({ tenant: ctx.config.tenant, client: attioClientFrom(ctx, node), files: ctx.files, fetch: ctx.fetch, ...(node === undefined ? {} : { node }) }),
  });
}
