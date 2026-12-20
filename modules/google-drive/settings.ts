// The one number an install may change about how Google Drive is read. It is
// read from the install's settings once per call; a value that cannot be read
// fails the call naming the setting, and is never replaced by the default.

import type { AdapterModuleDefinition } from 'module-kit/define';

/** A page of a folder's children holds 200, so this reads up to 10,000. */
export const DRIVE_FOLDER_PAGES_DEFAULT = 50;

export interface DriveSettings {
  /** The most pages of one folder's children one read may take. */
  folderPages: number;
}

export const DRIVE_SETTING_DECLARATIONS: NonNullable<AdapterModuleDefinition['settings']> = [
  {
    name: 'folder_pages',
    label: `The most pages of a folder's children one read may take, 200 children each (${DRIVE_FOLDER_PAGES_DEFAULT})`,
    optional: true,
  },
];

export function driveSettingsFrom(settings: Readonly<Record<string, string | undefined>>): DriveSettings {
  const raw = settings['folder_pages'];
  if (raw === undefined) return { folderPages: DRIVE_FOLDER_PAGES_DEFAULT };
  const pages = /^[0-9]+$/.test(raw) ? Number(raw) : NaN;
  if (!Number.isSafeInteger(pages) || pages < 1) {
    throw new Error(`Google Drive setting folder_pages: a whole number of at least 1 (default ${DRIVE_FOLDER_PAGES_DEFAULT}), got ${JSON.stringify(raw)}`);
  }
  return { folderPages: pages };
}
