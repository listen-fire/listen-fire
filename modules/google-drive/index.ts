// `@lf/google-drive`: Google Drive and Google Sheets as one module. The host
// hands it the install's Google credential (an OAuth token it keeps fresh: the
// module never refreshes), a fetch, its kv (the Drive items and spreadsheets
// the user granted, and the team's emails a created spreadsheet is shared
// with), its files (the bytes of a file a write is handed without a url) and
// the `spreadsheet:` construction argument. `ctx.config.baseUrlOverride` (the
// dev loop's fake) replaces Google's root URLs, Drive's and Sheets' alike.

import { defineModule, readHandedFile, type CredentialFields, type ModuleContext } from 'module-kit';

import { GoogleDriveAdapter, type GoogleDriveClientSource, type GoogleSheetsClientSource } from './adapter';
import { GoogleDriveClient } from './drive/drive_client';
import { GOOGLE_DRIVE_FILE_CREDENTIAL } from './google_oauth';
import { GOOGLE_DRIVE_MANIFEST } from './manifest';
import { GoogleSheetsApiClient } from './sheets/api_client';

/** A client per credential: a host hands back the same fields until the
 *  credential changes (a refresh), so one client serves until then. */
function clientFrom<C>(ctx: ModuleContext, make: (input: { token: string; baseUrl?: string }) => C): () => Promise<C> {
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
export function googleDriveClientFrom(ctx: ModuleContext): GoogleDriveClientSource {
  return clientFrom(ctx, ({ token, baseUrl }) => new GoogleDriveClient({ accessToken: async () => token, fetch: ctx.fetch, ...(baseUrl !== undefined ? { baseUrl } : {}) }));
}

/** The client the context's credential reaches Google Sheets with. */
export function googleSheetsClientFrom(ctx: ModuleContext): GoogleSheetsClientSource {
  return clientFrom(ctx, ({ token, baseUrl }) => new GoogleSheetsApiClient({ accessToken: async () => token, fetch: ctx.fetch, ...(baseUrl !== undefined ? { baseUrl } : {}) }));
}

export const googleDriveModule = defineModule({
  kind: 'adapter',
  name: '@lf/google-drive',
  manifest: GOOGLE_DRIVE_MANIFEST,
  credentials: [GOOGLE_DRIVE_FILE_CREDENTIAL],
  create: (ctx) => {
    const spreadsheet = ctx.config.constructionArgs.spreadsheet;
    return new GoogleDriveAdapter({
      driveClient: googleDriveClientFrom(ctx),
      sheetsClient: googleSheetsClientFrom(ctx),
      kv: ctx.kv,
      readFile: (ref) => readHandedFile(ctx, ref),
      log: ctx.log,
      tenant: ctx.config.tenant,
      ...(spreadsheet !== undefined ? { spreadsheet } : {}),
    });
  },
});

export default googleDriveModule;

export * from './adapter';
export * from './drive/drive_client';
export * from './drive/types';
export * from './grants';
export * from './google_oauth';
export * from './manifest';
export * from './sheets/api_client';
export { SPREADSHEET_META_TYPE, type SheetsTableId, type SheetTabId } from './sheets/types';
