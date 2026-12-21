// `@lf/google-drive`: Google Drive and Google Sheets as one module. The host
// hands it the install's Google credential (an OAuth token it keeps fresh: the
// module never refreshes), a fetch, its kept state (the Drive items and
// spreadsheets the connection was granted, and the team's emails a created
// spreadsheet is shared with) and the `spreadsheet:` construction argument.
// `ctx.config.baseUrlOverride` (the dev loop's fake) replaces Google's root
// URLs, Drive's and Sheets' alike. A Drive file's bytes are read out into
// the host's file store as they arrive (`resolveFileRef`); a file listen-fire
// holds is streamed from that store to Drive (`drive/write.ts`).

import { defineFilesModule, type CredentialFields, type ModuleContext, type ModuleFileStreams } from 'module-kit/define';

import { GoogleDriveAdapter, type GoogleDriveClientSource, type GoogleSheetsClientSource } from './adapter';
import { GoogleDriveClient } from './drive/drive_client';
import { readFileAtUrl } from './files';
import { GOOGLE_DRIVE_FILE_CREDENTIAL } from './google_oauth';
import { GOOGLE_DRIVE_MANIFEST } from './manifest';
import { DRIVE_SETTING_DECLARATIONS, driveSettingsFrom } from './settings';
import { GoogleSheetsApiClient } from './sheets/api_client';

/** A client per credential: a host hands back the same fields until the
 *  credential changes (a refresh), so one client serves until then. */
function clientFrom<C>(ctx: ModuleContext<ModuleFileStreams>, make: (input: { token: string; baseUrl?: string }) => C): () => Promise<C> {
  let last: { fields: CredentialFields; client: C } | undefined;
  return async () => {
    const fields = await ctx.credential.fields();
    if (last?.fields === fields) return last.client;
    const token = fields.access_token;
    if (token === undefined || token === '') {
      throw new Error('Google Drive: the connected credential holds no access token. Connect Google Drive.');
    }
    const client = make({ token, ...(ctx.config.baseUrlOverride !== undefined ? { baseUrl: ctx.config.baseUrlOverride } : {}) });
    last = { fields, client };
    return client;
  };
}

/** The client the context's credential reaches Google Drive with. */
export function googleDriveClientFrom(ctx: ModuleContext<ModuleFileStreams>): GoogleDriveClientSource {
  const { folderPages, folderPageSize, uploadSends } = driveSettingsFrom(ctx.config.constructionArgs);
  return clientFrom(ctx, ({ token, baseUrl }) => new GoogleDriveClient({ accessToken: async () => token, fetch: ctx.fetch, folderPages, folderPageSize, uploadSends, ...(baseUrl !== undefined ? { baseUrl } : {}) }));
}

/** The client the context's credential reaches Google Sheets with. */
export function googleSheetsClientFrom(ctx: ModuleContext<ModuleFileStreams>): GoogleSheetsClientSource {
  return clientFrom(ctx, ({ token, baseUrl }) => new GoogleSheetsApiClient({ accessToken: async () => token, fetch: ctx.fetch, ...(baseUrl !== undefined ? { baseUrl } : {}) }));
}

export const googleDriveModule = defineFilesModule({
  kind: 'adapter',
  name: '@lf/google-drive',
  manifest: GOOGLE_DRIVE_MANIFEST,
  settings: DRIVE_SETTING_DECLARATIONS,
  credentials: [GOOGLE_DRIVE_FILE_CREDENTIAL],
  create: (ctx) => {
    const spreadsheet = ctx.config.constructionArgs.spreadsheet;
    return new GoogleDriveAdapter({
      driveClient: googleDriveClientFrom(ctx),
      sheetsClient: googleSheetsClientFrom(ctx),
      kv: ctx.kv,
      readFile: (ref) => readFileAtUrl(ctx.fetch, ref),
      files: { read: (ref) => ctx.files.read(ref) },
      log: ctx.log,
      tenant: ctx.config.tenant,
      ...(spreadsheet !== undefined ? { spreadsheet } : {}),
    });
  },
});
