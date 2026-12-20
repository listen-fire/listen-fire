// The one number an install may change about how Dropbox is read. It is read
// from the install's settings once per call; a value that cannot be read fails
// the call naming the setting, and is never replaced by the default.

import type { AdapterModuleDefinition } from 'module-kit/define';

export interface DropboxSettings {
  /** The most pages of one folder's entries one read may take. */
  folderPages: number;
}

/** A page holds 2000 entries, Dropbox's most, so this reads up to 100,000. */
export const DEFAULT_DROPBOX_SETTINGS: DropboxSettings = { folderPages: 50 };

export const DROPBOX_SETTING_DECLARATIONS: NonNullable<AdapterModuleDefinition['settings']> = [
  {
    name: 'folder_pages',
    label: `The most pages of a folder's entries one read may take, 2000 entries each (${DEFAULT_DROPBOX_SETTINGS.folderPages})`,
    optional: true,
  },
];

export function dropboxSettingsFrom(settings: Readonly<Record<string, string | undefined>>): DropboxSettings {
  const raw = settings['folder_pages'];
  if (raw === undefined) return DEFAULT_DROPBOX_SETTINGS;
  const pages = /^[0-9]+$/.test(raw) ? Number(raw) : NaN;
  if (!Number.isSafeInteger(pages) || pages < 1) {
    throw new Error(`@lf/dropbox: the setting folder_pages must be a whole number, at least 1; it is ${JSON.stringify(raw)}.`);
  }
  return { folderPages: pages };
}
