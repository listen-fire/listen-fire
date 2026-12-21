// The numbers an install may change about how Google Drive is read. They are
// read from the install's settings once per call; a value that cannot be read
// fails the call naming the setting, and is never replaced by the default.

import type { AdapterModuleDefinition } from 'module-kit/define';

/** A page of a folder's children holds 200, so this reads up to 10,000. */
export const DRIVE_FOLDER_PAGES_DEFAULT = 50;

/** Drive allows up to 1000 children a page; a page of 200 is what the module has always asked for. */
export const DRIVE_FOLDER_PAGE_SIZE_DEFAULT = 200;
export const DRIVE_FOLDER_PAGE_SIZE_MOST = 1000;

/** The most PUTs one upload sends its session: an upload cut and resumed this often ends as one that may have made the file. */
export const DRIVE_UPLOAD_SENDS_DEFAULT = 20;

export interface DriveSettings {
  /** The most pages of one folder's children one read may take. */
  folderPages: number;
  /** The children one page of a folder asks for. */
  folderPageSize: number;
  /** The most PUTs one upload sends its session. */
  uploadSends: number;
}

export const DRIVE_SETTING_DECLARATIONS: NonNullable<AdapterModuleDefinition['settings']> = [
  {
    name: 'folder_pages',
    label: `The most pages of a folder's children one read may take, 200 children each (${DRIVE_FOLDER_PAGES_DEFAULT})`,
    optional: true,
  },
  {
    name: 'folder_page_size',
    label: `The children one page of a folder asks for, 1 to ${DRIVE_FOLDER_PAGE_SIZE_MOST} (${DRIVE_FOLDER_PAGE_SIZE_DEFAULT})`,
    optional: true,
  },
  {
    name: 'upload_sends',
    label: `The most times one upload sends its file, or the rest of it, after being cut off (${DRIVE_UPLOAD_SENDS_DEFAULT})`,
    optional: true,
  },
];

export function driveSettingsFrom(settings: Readonly<Record<string, string | undefined>>): DriveSettings {
  const whole = (name: string, fallback: number, most?: number): number => {
    const raw = settings[name];
    if (raw === undefined) return fallback;
    const value = /^[0-9]+$/.test(raw) ? Number(raw) : NaN;
    if (!Number.isSafeInteger(value) || value < 1 || (most !== undefined && value > most)) {
      const wanted = most === undefined ? 'a whole number of at least 1' : `a whole number from 1 to ${most}`;
      throw new Error(`Google Drive setting ${name}: ${wanted} (default ${fallback}), got ${JSON.stringify(raw)}`);
    }
    return value;
  };
  return {
    folderPages: whole('folder_pages', DRIVE_FOLDER_PAGES_DEFAULT),
    folderPageSize: whole('folder_page_size', DRIVE_FOLDER_PAGE_SIZE_DEFAULT, DRIVE_FOLDER_PAGE_SIZE_MOST),
    uploadSends: whole('upload_sends', DRIVE_UPLOAD_SENDS_DEFAULT),
  };
}
