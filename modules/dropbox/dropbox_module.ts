// `@lf/dropbox`: Dropbox as a module. The host hands it the install's OAuth
// credential — already refreshed, the host's job — and a fetch; the module
// builds a client per call from them, so a token refreshed between calls is
// read by the next one. `ctx.config.baseUrlOverride` (the dev loop's fake)
// wins over the credential's own base URL. Bytes a write carries are read
// through `ctx.files` as a stream and sent in one request; a file the module
// returns is a handle (a Dropbox path) the host redeems through
// `resolveFileRef`, which answers the download's body for the kit to store.

import { defineFilesModule, type CredentialFields, type ModuleContext, type ModuleFileStreams } from 'module-kit/define';

import { DOCUMENT_STORE_OWNER, type FileRef } from 'engine-contracts';

import { DropboxAdapter, type DropboxClientSource } from './adapter';
import { DropboxClient } from './api_client';
import { DROPBOX_MANIFEST, DROPBOX_OAUTH2 } from './manifest';
import { DROPBOX_SETTING_DECLARATIONS, dropboxSettingsFrom } from './settings';

/** The client the context's credential reaches Dropbox with. */
export function dropboxClientFrom(ctx: ModuleContext<ModuleFileStreams>): DropboxClientSource {
  // The client for the fields last read: a host hands back the same fields
  // until the credential changes, so one client serves until then.
  let last: { fields: CredentialFields; folderPages: number; client: DropboxClient } | undefined;
  return async () => {
    const fields = await ctx.credential.fields();
    // Read on every call, so a changed setting applies to the next one and a value that cannot be read fails that call by name.
    const { folderPages } = dropboxSettingsFrom(ctx.config.constructionArgs);
    if (last?.fields === fields && last.folderPages === folderPages) return last.client;
    const accessToken = fields.access_token;
    if (accessToken === undefined || accessToken === '') {
      throw new Error('Dropbox: the connected credential holds no access token. Connect Dropbox.');
    }
    const baseUrl = ctx.config.baseUrlOverride ?? fields.baseUrl;
    const client = new DropboxClient(accessToken, { fetch: ctx.fetch, log: ctx.log, folderPages, ...(baseUrl !== undefined && baseUrl !== '' ? { baseUrl } : {}) });
    last = { fields, folderPages, client };
    return client;
  };
}

/** In a component a response body is an async iterable of chunks with no reader, so a body is iterated, never read through `getReader`. */
function isChunks(body: unknown): body is AsyncIterable<Uint8Array> {
  return typeof body === 'object' && body !== null && typeof Reflect.get(body, Symbol.asyncIterator) === 'function';
}

/** The bytes of a file a write carries, as a stream opened again for each send. A file the host stores is read through `ctx.files`, which is every file of a write the host fetches. A file that carries only a link (a vendor answered a url and nothing else, or the write was made outside a run) is refused there, so it is read from that link, fetched anew for each send. */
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

export function defineDropboxModule() {
  return defineFilesModule({
    kind: 'adapter',
    name: '@lf/dropbox',
    manifest: DROPBOX_MANIFEST,
    // How many pages of a folder one read takes; a value that cannot be read fails the call (`settings.ts`).
    settings: DROPBOX_SETTING_DECLARATIONS,
    // The stored payload the connect flow writes: `{ accessToken, refreshToken,
    // expiresAt }` (the host reads it as the protocol's token fields), and
    // `baseUrl` where the dev loop redirects it.
    credentials: [
      {
        name: 'dropbox',
        kind: 'oauth2',
        fields: [{ name: 'baseUrl', label: 'Base URL', secret: false, optional: true }],
        oauth2: DROPBOX_OAUTH2,
      },
    ],
    create: (ctx) => {
      const adapter = new DropboxAdapter({ client: dropboxClientFrom(ctx), files: { read: (ref) => handedFileStream(ctx, ref) }, log: ctx.log });
      // A download is answered with the response body, which the kit stores through the host.
      return Object.assign(adapter, { resolveFileRef: (input: { ref: FileRef }) => adapter.download(input) });
    },
  });
}
