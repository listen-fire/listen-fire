// `@lf/dropbox`: Dropbox as a module. The host hands it the install's OAuth
// credential — already refreshed, the host's job — and a fetch; the module
// builds a client per call from them, so a token refreshed between calls is
// read by the next one. `ctx.config.baseUrlOverride` (the dev loop's fake)
// wins over the credential's own base URL. Bytes a write carries are read
// through `ctx.files` as a stream and sent in one request; a file the module
// returns is a handle (a Dropbox path) the host redeems through
// `resolveFileRef`, which answers the download's body for the kit to store.

import { defineFilesModule, type CredentialFields, type ModuleContext, type ModuleFileStreams } from 'module-kit/define';

import type { FileRef } from 'engine-contracts';

import { DropboxAdapter, type DropboxClientSource } from './adapter';
import { DropboxClient } from './api_client';
import { DROPBOX_MANIFEST, DROPBOX_OAUTH2 } from './manifest';

/** The client the context's credential reaches Dropbox with. */
export function dropboxClientFrom(ctx: ModuleContext<ModuleFileStreams>): DropboxClientSource {
  // The client for the fields last read: a host hands back the same fields
  // until the credential changes, so one client serves until then.
  let last: { fields: CredentialFields; client: DropboxClient } | undefined;
  return async () => {
    const fields = await ctx.credential.fields();
    if (last?.fields === fields) return last.client;
    const accessToken = fields.access_token;
    if (accessToken === undefined || accessToken === '') {
      throw new Error('Dropbox: the connected credential holds no access token. Connect Dropbox.');
    }
    const baseUrl = ctx.config.baseUrlOverride ?? fields.baseUrl;
    const client = new DropboxClient(accessToken, { fetch: ctx.fetch, log: ctx.log, ...(baseUrl !== undefined && baseUrl !== '' ? { baseUrl } : {}) });
    last = { fields, client };
    return client;
  };
}

export function defineDropboxModule() {
  return defineFilesModule({
    kind: 'adapter',
    name: '@lf/dropbox',
    manifest: DROPBOX_MANIFEST,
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
      const adapter = new DropboxAdapter({ client: dropboxClientFrom(ctx), files: ctx.files, log: ctx.log });
      // A download is answered with the response body, which the kit stores through the host.
      return Object.assign(adapter, { resolveFileRef: (input: { ref: FileRef }) => adapter.download(input) });
    },
  });
}
