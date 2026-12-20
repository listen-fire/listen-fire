// The numbers an install may change about how far Gmail is read: one walk of
// `Messages`, and a poll's resync. Each is read from the install's settings once per call; a value that
// cannot be read fails the call naming the setting, and is never replaced by
// the default.

import type { AdapterModuleDefinition } from 'module-kit/define';

export const GMAIL_SEARCH_CEILING_DEFAULT = 100;
/** Every message is its own request, so the ceiling stays well under what one list page may hold. */
export const GMAIL_SEARCH_CEILING_MOST = 500;
export const GMAIL_SEARCH_PAGES_DEFAULT = 20;
export const GMAIL_RESYNC_PAGES_DEFAULT = 50;

export interface GmailSettings {
  /** The most messages one walk of `Messages` answers. */
  searchCeiling: number;
  /** The most pages of Gmail's list one walk may read. */
  searchPages: number;
  /** The most pages of Gmail's list one resync (after Gmail dropped its change marker) may read. */
  resyncPages: number;
}

export const GMAIL_DEFAULT_SETTINGS: GmailSettings = {
  searchCeiling: GMAIL_SEARCH_CEILING_DEFAULT,
  searchPages: GMAIL_SEARCH_PAGES_DEFAULT,
  resyncPages: GMAIL_RESYNC_PAGES_DEFAULT,
};

export const GMAIL_SETTING_DECLARATIONS: NonNullable<AdapterModuleDefinition['settings']> = [
  {
    name: 'search_ceiling',
    label: `The most messages one walk of Messages reads, 1 to ${GMAIL_SEARCH_CEILING_MOST} (${GMAIL_SEARCH_CEILING_DEFAULT})`,
    optional: true,
  },
  {
    name: 'search_pages',
    label: `The most pages of Gmail's list one walk may read (${GMAIL_SEARCH_PAGES_DEFAULT})`,
    optional: true,
  },
  {
    name: 'resync_pages',
    label: `The most pages of 100 messages one resync of Messages may read, after Gmail dropped its change marker (${GMAIL_RESYNC_PAGES_DEFAULT})`,
    optional: true,
  },
];

export function gmailSettingsFrom(settings: Readonly<Record<string, string | undefined>>): GmailSettings {
  return {
    searchCeiling: wholeNumber(settings['search_ceiling'], {
      name: 'search_ceiling',
      range: { least: 1, most: GMAIL_SEARCH_CEILING_MOST },
      fallback: GMAIL_SEARCH_CEILING_DEFAULT,
    }),
    searchPages: wholeNumber(settings['search_pages'], {
      name: 'search_pages',
      range: { least: 1 },
      fallback: GMAIL_SEARCH_PAGES_DEFAULT,
    }),
    resyncPages: wholeNumber(settings['resync_pages'], {
      name: 'resync_pages',
      range: { least: 1 },
      fallback: GMAIL_RESYNC_PAGES_DEFAULT,
    }),
  };
}

function wholeNumber(
  raw: string | undefined,
  setting: { name: string; range: { least: number; most?: number }; fallback: number },
): number {
  if (raw === undefined) return setting.fallback;
  const { least, most } = setting.range;
  const value = /^[0-9]+$/.test(raw) ? Number(raw) : NaN;
  if (!Number.isSafeInteger(value) || value < least || (most !== undefined && value > most)) {
    const wanted = most === undefined ? `a whole number of at least ${least}` : `a whole number from ${least} to ${most}`;
    throw new Error(`Gmail setting ${setting.name}: ${wanted} (default ${setting.fallback}), got ${JSON.stringify(raw)}`);
  }
  return value;
}
