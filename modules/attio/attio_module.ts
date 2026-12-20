// `@lf/attio`: Attio as a module. The host hands it the install's OAuth
// credential (the protocol's access token, optionally a base URL), a fetch and
// its files. A connection holds one of two credentials: an OAuth sign-in
// (`attio`) or a static access token the user created in Attio
// (`attio_token`); both reach the client as the same bearer token; the module builds one client per token, so a workspace's cached
// attributes are shared by every install on that token. Attio's tokens do not
// expire. `ctx.config.baseUrlOverride` (the dev loop's fake) wins over the
// credential's own base URL. Deliveries are signed with the secret Attio
// issued for the webhook; the host refuses one with no secret or a bad
// signature, and hands the rest to `preprocessInbound`, whose arrivals land
// on each changed record's `Changes`. Bytes a write carries are read through
// `ctx.files` as a stream and sent as one multipart part; a file the module
// returns is a handle (Attio's file id) the host redeems through
// `resolveFileRef`, which answers Attio's download body for the kit to store.

import { DOCUMENT_STORE_OWNER, type FileRef } from 'engine-contracts';
import { defineFilesModule, type ModuleContext, type ModuleFileStreams } from 'module-kit/define';

import { AttioAdapter } from './adapter';
import { getAttioClient, type AttioAPIClient } from './api_client';
import { ATTIO_MANIFEST } from './manifest';
import { attioOAuth2 } from './oauth';
import { ATTIO_SETTING_DECLARATIONS, attributePagesFrom, judgeCandidatesFrom, retryAttemptsFrom, schemaCacheSecondsFrom, uploadAttemptsFrom } from './settings';

/** The client the context's credential reaches Attio with, over the context's fetch. */
export function attioClientFrom(ctx: ModuleContext<ModuleFileStreams>): () => Promise<AttioAPIClient> {
  return async () => {
    const fields = await ctx.credential.fields();
    const token = fields.access_token ?? fields.accessToken;
    if (token === undefined || token === '') {
      throw new Error('Attio: the connected credential holds no access token. Connect Attio again.');
    }
    const baseUrl = ctx.config.baseUrlOverride ?? fields.baseUrl;
    return getAttioClient(token, baseUrl === '' ? undefined : baseUrl, {
      fetch: ctx.fetch,
      attributePages: () => attributePagesFrom(ctx.config.constructionArgs),
      retryAttempts: () => retryAttemptsFrom(ctx.config.constructionArgs),
      uploadAttempts: () => uploadAttemptsFrom(ctx.config.constructionArgs),
    });
  };
}

/** In a component a response body is an async iterable of chunks with no reader, so a body is iterated, never read through `getReader`. */
function isChunks(body: unknown): body is AsyncIterable<Uint8Array> {
  return typeof body === 'object' && body !== null && typeof Reflect.get(body, Symbol.asyncIterator) === 'function';
}

/** The bytes of a file a write carries, as a stream opened again for each attempt. A file the host stores is read through `ctx.files`. A file that carries only a link (a program made it from a web address, or the write was made outside a run) is read from that link, fetched anew for each attempt. */
export function handedFileStream(ctx: Pick<ModuleContext<ModuleFileStreams>, 'fetch' | 'files'>, ref: FileRef): AsyncIterable<Uint8Array> {
  const link = ref.url;
  const stored = ref.source !== undefined && 'ownerAdapterType' in ref.source && ref.source.ownerAdapterType === DOCUMENT_STORE_OWNER;
  if (stored || typeof link !== 'string' || link === '') return ctx.files.read(ref);
  return (async function* () {
    const answer = await ctx.fetch(link);
    if (!answer.ok) throw new Error(`the file${ref.name !== undefined ? ` '${ref.name}'` : ''} could not be fetched from its url (status ${answer.status})`);
    const body: unknown = answer.body;
    if (!isChunks(body)) throw new Error(`the file${ref.name !== undefined ? ` '${ref.name}'` : ''} came with no body`);
    yield* body;
  })();
}

/** `@lf/attio`. */
export function defineAttioModule() {
  return defineFilesModule({
    kind: 'adapter',
    name: '@lf/attio',
    manifest: ATTIO_MANIFEST,
    // How far one read or one search for a match goes before it fails by name (`settings.ts`).
    settings: ATTIO_SETTING_DECLARATIONS,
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
    create: (ctx) => {
      const adapter = new AttioAdapter({
        tenant: ctx.config.tenant,
        client: attioClientFrom(ctx),
        files: { read: (ref) => handedFileStream(ctx, ref) },
        judgeCandidates: () => judgeCandidatesFrom(ctx.config.constructionArgs),
        schemaCacheSeconds: () => schemaCacheSecondsFrom(ctx.config.constructionArgs),
      });
      // A download is answered with the response body, which the kit stores through the host.
      return Object.assign(adapter, { resolveFileRef: (input: { ref: FileRef }) => adapter.download(input) });
    },
  });
}
