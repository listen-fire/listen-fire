// The Drive items granted to this install, kept in its kv. Under the
// `drive.file` scope a token sees only the files the user picked (or the app
// created), so the grants are the only roots there are. The host keeps them
// (its kept state for the module; on the platform, the grants table its
// picker writes), and a run adds one by writing a `Grant` (drive/write.ts).
// Keys `granted/<itemId>` hold `{ mimeType, name }`.
//
// One store, two views of it: Drive reads every grant (a folder or any file),
// Sheets reads only the spreadsheets (a spreadsheet is a Drive file too).
// `team/emails` is the host's answer for who a created spreadsheet is shared
// with.

import type { ModuleKv } from 'module-kit';

import { z } from 'zod';

export const GRANTED_PREFIX = 'granted/';
export const TEAM_EMAILS_KEY = 'team/emails';

/** Drive's mime type for a spreadsheet: the grants Sheets reads. */
export const SPREADSHEET_MIME = 'application/vnd.google-apps.spreadsheet';

const grantValue = z.object({ mimeType: z.string(), name: z.string().nullable() });

export interface GrantedDriveItem {
  itemId: string;
  mimeType: string;
  name: string | null;
}

export interface GrantedSpreadsheet {
  spreadsheetId: string;
  name: string | null;
}

/** Every grant, in grant order. */
async function grantedItems(kv: ModuleKv): Promise<GrantedDriveItem[]> {
  return (await kv.list(GRANTED_PREFIX)).map(({ key, value }) => {
    const parsed = grantValue.safeParse(value);
    if (!parsed.success) throw new Error(`Google Drive: the grant kept under "${key}" is not { mimeType, name }`);
    return { itemId: key.slice(GRANTED_PREFIX.length), ...parsed.data };
  });
}

/** Drive's view: every grant. */
export interface DriveGrants {
  /** In the order the host lists its keys. */
  list(): Promise<GrantedDriveItem[]>;
  grant(item: GrantedDriveItem): Promise<void>;
  /** Forgets the item; one that was not granted is left as it is. */
  revoke(itemId: string): Promise<void>;
}

export function driveGrants(kv: ModuleKv): DriveGrants {
  return {
    list: () => grantedItems(kv),
    grant: ({ itemId, mimeType, name }) => kv.set(`${GRANTED_PREFIX}${itemId}`, { mimeType, name }),
    revoke: (itemId) => kv.delete(`${GRANTED_PREFIX}${itemId}`),
  };
}

/** Sheets' view: the granted spreadsheets, and the spreadsheets it creates. */
export interface SpreadsheetGrants {
  /** In grant order. */
  list(): Promise<GrantedSpreadsheet[]>;
  grant(input: { spreadsheetId: string; name: string | null }): Promise<void>;
  /** The team's emails, as the host answers them; empty when it answers none. */
  teamEmails(): Promise<string[]>;
}

export function spreadsheetGrants(kv: ModuleKv): SpreadsheetGrants {
  return {
    async list() {
      return (await grantedItems(kv))
        .filter((item) => item.mimeType === SPREADSHEET_MIME)
        .map((item) => ({ spreadsheetId: item.itemId, name: item.name }));
    },
    async grant({ spreadsheetId, name }) {
      await kv.set(`${GRANTED_PREFIX}${spreadsheetId}`, { mimeType: SPREADSHEET_MIME, name });
    },
    async teamEmails() {
      const emails = z.array(z.string()).safeParse((await kv.get(TEAM_EMAILS_KEY)) ?? []);
      if (!emails.success) throw new Error(`Google Drive: "${TEAM_EMAILS_KEY}" is not a list of emails`);
      return emails.data;
    },
  };
}
