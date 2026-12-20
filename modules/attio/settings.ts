import type { AdapterModuleDefinition } from 'module-kit/define';

/** `judge_candidates`: the most records one write's search for a match hands to the engine's judge (10). */
export const DEFAULT_JUDGE_CANDIDATES = 10;
/** The judge reads every candidate it is offered, and the search for them costs a request a 500: past a thousand, a unique by is not narrowing. */
export const MOST_JUDGE_CANDIDATES = 1000;

/** `attribute_pages`: the most pages of 500 attributes one object or list is read in (20, so 10,000 attributes). */
export const DEFAULT_ATTRIBUTE_PAGES = 20;

/** `retry_attempts`: the tries of one request in all (5), the delays between them 1, 5, 25 and 125 seconds. */
export const DEFAULT_RETRY_ATTEMPTS = 5;
export const MOST_RETRY_ATTEMPTS = 20;

/** `upload_attempts`: the tries to place an uploaded file under a name that does not collide (5). */
export const DEFAULT_UPLOAD_ATTEMPTS = 5;
export const MOST_UPLOAD_ATTEMPTS = 50;

/** `schema_cache_seconds`: how long the objects, the lists, a list's attributes and an attribute's options are kept (10 minutes). */
export const DEFAULT_SCHEMA_CACHE_SECONDS = 600;
export const MOST_SCHEMA_CACHE_SECONDS = 86_400;

/** The settings an install may give, all optional. */
export const ATTIO_SETTING_DECLARATIONS: NonNullable<AdapterModuleDefinition['settings']> = [
  { name: 'judge_candidates', label: `Most records one write's search for a match may find before the write refuses, 1 to ${MOST_JUDGE_CANDIDATES} (${DEFAULT_JUDGE_CANDIDATES})`, optional: true },
  { name: 'attribute_pages', label: `Most pages of 500 attributes one object or list is read in (${DEFAULT_ATTRIBUTE_PAGES})`, optional: true },
  { name: 'retry_attempts', label: `How many times in all one request is tried again after a failure that may pass, 1 to ${MOST_RETRY_ATTEMPTS}; the waits between tries are 1, 5, 25 and 125 seconds (${DEFAULT_RETRY_ATTEMPTS})`, optional: true },
  { name: 'upload_attempts', label: `How many names one uploaded file is tried under when its name is taken, 1 to ${MOST_UPLOAD_ATTEMPTS} (${DEFAULT_UPLOAD_ATTEMPTS})`, optional: true },
  { name: 'schema_cache_seconds', label: `How long, in seconds, the objects, lists, attributes and options read from Attio are kept, 1 to ${MOST_SCHEMA_CACHE_SECONDS} (${DEFAULT_SCHEMA_CACHE_SECONDS})`, optional: true },
];

/** A whole number setting of at least 1 (and at most `most`, when given). A value that is not one throws, naming the setting: it is never replaced by the default. */
function wholeSetting(settings: Readonly<Record<string, string | undefined>>, { name, fallback, most }: { name: string; fallback: number; most?: number }): number {
  const raw = settings[name];
  if (raw === undefined) return fallback;
  const count = /^[0-9]+$/.test(raw) ? Number(raw) : NaN;
  if (!Number.isSafeInteger(count) || count < 1 || (most !== undefined && count > most)) {
    const wanted = most === undefined ? 'a whole number, at least 1' : `a whole number from 1 to ${most}`;
    throw new Error(`@lf/attio: the setting ${name} must be ${wanted}; it is ${JSON.stringify(raw)}.`);
  }
  return count;
}

export function judgeCandidatesFrom(settings: Readonly<Record<string, string | undefined>>): number {
  return wholeSetting(settings, { name: 'judge_candidates', fallback: DEFAULT_JUDGE_CANDIDATES, most: MOST_JUDGE_CANDIDATES });
}

export function attributePagesFrom(settings: Readonly<Record<string, string | undefined>>): number {
  return wholeSetting(settings, { name: 'attribute_pages', fallback: DEFAULT_ATTRIBUTE_PAGES });
}

export function retryAttemptsFrom(settings: Readonly<Record<string, string | undefined>>): number {
  return wholeSetting(settings, { name: 'retry_attempts', fallback: DEFAULT_RETRY_ATTEMPTS, most: MOST_RETRY_ATTEMPTS });
}

export function uploadAttemptsFrom(settings: Readonly<Record<string, string | undefined>>): number {
  return wholeSetting(settings, { name: 'upload_attempts', fallback: DEFAULT_UPLOAD_ATTEMPTS, most: MOST_UPLOAD_ATTEMPTS });
}

export function schemaCacheSecondsFrom(settings: Readonly<Record<string, string | undefined>>): number {
  return wholeSetting(settings, { name: 'schema_cache_seconds', fallback: DEFAULT_SCHEMA_CACHE_SECONDS, most: MOST_SCHEMA_CACHE_SECONDS });
}
