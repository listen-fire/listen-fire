// The one number an install may change about how the List Entries poll reads.
// It is read from the install's settings once per call; a value that cannot be
// read fails the call naming the setting, and is never replaced by the default.

import type { AdapterModuleDefinition } from 'module-kit/define';

/** A page holds up to 100 entries, so one poll delivers up to about 2,000 new entries of a list before it carries on at the next poll. */
export const EVERTRACE_LIST_PAGES_DEFAULT = 20;

export interface EvertraceSettings {
  /** The most pages of one list's entries one poll delivers from (finding where to read is counted apart). */
  listPages: number;
}

export const EVERTRACE_DEFAULT_SETTINGS: EvertraceSettings = { listPages: EVERTRACE_LIST_PAGES_DEFAULT };

export const EVERTRACE_SETTING_DECLARATIONS: NonNullable<AdapterModuleDefinition['settings']> = [
  {
    name: 'list_pages',
    label: `The most pages of one list's entries one poll delivers from, 100 entries or fewer each; the rest is read at the next poll (${EVERTRACE_LIST_PAGES_DEFAULT})`,
    optional: true,
  },
];

export function evertraceSettingsFrom(settings: Readonly<Record<string, string | undefined>>): EvertraceSettings {
  const raw = settings['list_pages'];
  if (raw === undefined) return { listPages: EVERTRACE_LIST_PAGES_DEFAULT };
  const pages = /^[0-9]+$/.test(raw) ? Number(raw) : NaN;
  if (!Number.isSafeInteger(pages) || pages < 1) {
    throw new Error(`Evertrace setting list_pages: a whole number of at least 1 (default ${EVERTRACE_LIST_PAGES_DEFAULT}), got ${JSON.stringify(raw)}`);
  }
  return { listPages: pages };
}
