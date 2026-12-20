import type { AdapterModuleDefinition } from 'module-kit/define';

/** `judge_candidates`: the most near records one fuzzy write sends to the judge (10). */
export const DEFAULT_JUDGE_CANDIDATES = 10;

/** `search_records`: the most records one identity search reads before the write refuses (5000). */
export const DEFAULT_SEARCH_RECORDS = 5000;

/** `interaction_windows`: the most windows of 364 days one read of a record's interactions goes back (5). */
export const DEFAULT_INTERACTION_WINDOWS = 5;

/** `interaction_pages`: the most pages one request for interactions follows (20). */
export const DEFAULT_INTERACTION_PAGES = 20;

/** `schema_cache_seconds`: how long the workspace's field catalog, lists and key owner answer a call (5 minutes). */
export const DEFAULT_SCHEMA_CACHE_SECONDS = 300;
export const MOST_SCHEMA_CACHE_SECONDS = 86_400;

/** `refused_key_seconds`: how long Affinity's refusal of an API key answers the calls that follow it (10). */
export const DEFAULT_REFUSED_KEY_SECONDS = 10;
export const MOST_REFUSED_KEY_SECONDS = 3_600;

/** `held_shapes`: how many credentials' workspace shapes one process holds; the oldest is dropped past it and read again (256). */
export const DEFAULT_HELD_SHAPES = 256;
export const MOST_HELD_SHAPES = 10_000;

/** `page_size`: records per request of a search or a list (500, the most the module has asked for). */
export const DEFAULT_PAGE_SIZE = 500;

/** The settings an install may give, all optional. */
export const AFFINITY_SETTING_DECLARATIONS: NonNullable<AdapterModuleDefinition['settings']> = [
  { name: 'judge_candidates', label: `Most candidates sent to the judge (${DEFAULT_JUDGE_CANDIDATES})`, optional: true },
  { name: 'search_records', label: `Most records one search for a match reads (${DEFAULT_SEARCH_RECORDS})`, optional: true },
  { name: 'interaction_windows', label: `Most windows of 364 days one read of a record's interactions goes back (${DEFAULT_INTERACTION_WINDOWS})`, optional: true },
  { name: 'interaction_pages', label: `Most pages one request for interactions follows (${DEFAULT_INTERACTION_PAGES})`, optional: true },
  { name: 'schema_cache_seconds', label: `How long, in seconds, the workspace's fields, lists and key owner are kept before they are read again, 1 to ${MOST_SCHEMA_CACHE_SECONDS} (${DEFAULT_SCHEMA_CACHE_SECONDS})`, optional: true },
  { name: 'refused_key_seconds', label: `How long, in seconds, Affinity's refusal of an API key answers the calls after it, 0 to ${MOST_REFUSED_KEY_SECONDS} (${DEFAULT_REFUSED_KEY_SECONDS})`, optional: true },
  { name: 'held_shapes', label: `How many credentials' workspace shapes one process holds, 1 to ${MOST_HELD_SHAPES} (${DEFAULT_HELD_SHAPES})`, optional: true },
  { name: 'page_size', label: `Records one request of a search or a list asks for, 1 to ${DEFAULT_PAGE_SIZE} (${DEFAULT_PAGE_SIZE})`, optional: true },
];

/** A whole number setting of at least 1. A value that is not one throws, naming the setting: it is never replaced by the default. */
function wholeSetting(settings: Readonly<Record<string, string | undefined>>, { name, fallback, least = 1, most }: { name: string; fallback: number; least?: number; most?: number }): number {
  const raw = settings[name];
  if (raw === undefined) return fallback;
  const count = /^[0-9]+$/.test(raw) ? Number(raw) : NaN;
  if (!Number.isSafeInteger(count) || count < least || (most !== undefined && count > most)) {
    const wanted = most === undefined ? `a whole number, at least ${least}` : `a whole number from ${least} to ${most}`;
    throw new Error(`@lf/affinity: the setting ${name} must be ${wanted}; it is ${JSON.stringify(raw)}.`);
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

export function schemaCacheSecondsFrom(settings: Readonly<Record<string, string | undefined>>): number {
  return wholeSetting(settings, { name: 'schema_cache_seconds', fallback: DEFAULT_SCHEMA_CACHE_SECONDS, most: MOST_SCHEMA_CACHE_SECONDS });
}

export function refusedKeySecondsFrom(settings: Readonly<Record<string, string | undefined>>): number {
  return wholeSetting(settings, { name: 'refused_key_seconds', fallback: DEFAULT_REFUSED_KEY_SECONDS, least: 0, most: MOST_REFUSED_KEY_SECONDS });
}

export function heldShapesFrom(settings: Readonly<Record<string, string | undefined>>): number {
  return wholeSetting(settings, { name: 'held_shapes', fallback: DEFAULT_HELD_SHAPES, most: MOST_HELD_SHAPES });
}

export function pageSizeFrom(settings: Readonly<Record<string, string | undefined>>): number {
  return wholeSetting(settings, { name: 'page_size', fallback: DEFAULT_PAGE_SIZE, most: DEFAULT_PAGE_SIZE });
}
