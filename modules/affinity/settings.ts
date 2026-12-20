import type { AdapterModuleDefinition } from 'module-kit/define';

/** `judge_candidates`: the most near records one fuzzy write sends to the judge (10). */
export const DEFAULT_JUDGE_CANDIDATES = 10;

/** `search_records`: the most records one identity search reads before the write refuses (5000). */
export const DEFAULT_SEARCH_RECORDS = 5000;

/** `interaction_windows`: the most windows of 364 days one read of a record's interactions goes back (5). */
export const DEFAULT_INTERACTION_WINDOWS = 5;

/** `interaction_pages`: the most pages one request for interactions follows (20). */
export const DEFAULT_INTERACTION_PAGES = 20;

/** The settings an install may give, all optional. */
export const AFFINITY_SETTING_DECLARATIONS: NonNullable<AdapterModuleDefinition['settings']> = [
  { name: 'judge_candidates', label: `Most candidates sent to the judge (${DEFAULT_JUDGE_CANDIDATES})`, optional: true },
  { name: 'search_records', label: `Most records one search for a match reads (${DEFAULT_SEARCH_RECORDS})`, optional: true },
  { name: 'interaction_windows', label: `Most windows of 364 days one read of a record's interactions goes back (${DEFAULT_INTERACTION_WINDOWS})`, optional: true },
  { name: 'interaction_pages', label: `Most pages one request for interactions follows (${DEFAULT_INTERACTION_PAGES})`, optional: true },
];

/** A whole number setting of at least 1. A value that is not one throws, naming the setting: it is never replaced by the default. */
function wholeSetting(settings: Readonly<Record<string, string | undefined>>, { name, fallback }: { name: string; fallback: number }): number {
  const raw = settings[name];
  if (raw === undefined) return fallback;
  const count = /^[0-9]+$/.test(raw) ? Number(raw) : NaN;
  if (!Number.isSafeInteger(count) || count < 1) {
    throw new Error(`@lf/affinity: the setting ${name} must be a whole number, at least 1; it is ${JSON.stringify(raw)}.`);
  }
  return count;
}

/** The judge's limit from an install's settings. */
export function judgeCandidatesFrom(settings: Readonly<Record<string, string | undefined>>): number {
  return wholeSetting(settings, { name: 'judge_candidates', fallback: DEFAULT_JUDGE_CANDIDATES });
}

/** The search's limit from an install's settings. */
export function searchRecordsFrom(settings: Readonly<Record<string, string | undefined>>): number {
  return wholeSetting(settings, { name: 'search_records', fallback: DEFAULT_SEARCH_RECORDS });
}

/** How many windows back a read of interactions goes, from an install's settings. */
export function interactionWindowsFrom(settings: Readonly<Record<string, string | undefined>>): number {
  return wholeSetting(settings, { name: 'interaction_windows', fallback: DEFAULT_INTERACTION_WINDOWS });
}

/** How many pages one request for interactions follows, from an install's settings. */
export function interactionPagesFrom(settings: Readonly<Record<string, string | undefined>>): number {
  return wholeSetting(settings, { name: 'interaction_pages', fallback: DEFAULT_INTERACTION_PAGES });
}
